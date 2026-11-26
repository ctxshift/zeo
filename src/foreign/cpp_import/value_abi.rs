use super::inspect::ClassProbe;
use super::select::{field, location, record_key, split_top_level, value_type};
use super::{
    Declaration, Field, Function, HandleMode, RecordUse, SelectionRequest, ValueStructDef,
    ValueType,
};
use clang::{Entity, EntityKind, TypeKind};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

#[must_use]
pub fn default_type_name(cpp_type: &str) -> String {
    let leaf = split_top_level(cpp_type, "::")
        .ok()
        .and_then(|segments| segments.last().copied())
        .unwrap_or(cpp_type);
    leaf.split('<').next().unwrap_or(leaf).trim().to_owned()
}

#[must_use]
pub fn declaration_types(declaration: &Declaration) -> Vec<(&ValueType, bool)> {
    fn functions(functions: &[Function]) -> Vec<(&ValueType, bool)> {
        functions
            .iter()
            .flat_map(|f| {
                f.parameters
                    .iter()
                    .map(|ty| (ty, true))
                    .chain([(&f.result, false)])
            })
            .collect()
    }
    match declaration {
        Declaration::Functions(items) => functions(items),
        Declaration::Class(class) => {
            let mut types = functions(&class.constructors);
            types.extend(functions(&class.methods));
            for (field, _) in &class.fields {
                types.extend(field_types(field));
            }
            types
        }
        Declaration::Field(field) => field_types(field).collect(),
        Declaration::Constant(_) | Declaration::ValueStruct(_) => Vec::new(),
    }
}

fn field_types(field: &Field) -> impl Iterator<Item = (&ValueType, bool)> {
    std::iter::once((&field.ty, false)).chain((!field.readonly).then_some((&field.ty, true)))
}

pub(super) fn resolve(
    probe: &ClassProbe<'_, '_>,
    selections: &[SelectionRequest],
    names: &[String],
    declarations: &mut [Declaration],
) -> Result<(), String> {
    let mut resolver = Resolver {
        probe,
        classes: BTreeMap::new(),
        records: BTreeMap::new(),
        explicit_records: BTreeSet::new(),
    };
    for ((selection, display), declaration) in selections.iter().zip(names).zip(&mut *declarations)
    {
        let alias = || {
            selection
                .alias
                .clone()
                .unwrap_or_else(|| default_type_name(&selection.name))
        };
        match declaration {
            Declaration::Class(class) => {
                let aliases = resolver
                    .classes
                    .entry(class.type_key.clone())
                    .or_insert_with(|| ClassAliases {
                        first_name: alias(),
                        first_owned: class.owned,
                        first_non_owning: None,
                    });
                if !class.owned {
                    aliases.first_non_owning.get_or_insert_with(alias);
                }
            }
            Declaration::ValueStruct(record) => {
                record.zeo_name = alias();
                if !resolver.explicit_records.insert(record.key.clone()) {
                    return Err(format!(
                        "selection '{display}': duplicate C++ value type '{}'",
                        record.cpp_type
                    ));
                }
                resolver
                    .records
                    .insert(record.key.clone(), Ok(RecordState::Pending(record.clone())));
            }
            _ => {}
        }
    }
    // Finish explicit records first so their validation errors point to the value selection.
    for (display, declaration) in names.iter().zip(&mut *declarations) {
        if let Declaration::ValueStruct(record) = declaration {
            *record = resolver
                .record(&record.key, &record.cpp_type)
                .map_err(|error| format!("selection '{display}': {error}"))?;
        }
    }
    for (display, declaration) in names.iter().zip(declarations) {
        resolver
            .declaration(declaration)
            .map_err(|error| format!("selection '{display}': {error}"))?;
    }
    Ok(())
}

struct Resolver<'a, 'index, 'clang> {
    probe: &'a ClassProbe<'index, 'clang>,
    classes: BTreeMap<String, ClassAliases>,
    records: BTreeMap<String, Result<RecordState, String>>,
    explicit_records: BTreeSet<String>,
}

struct ClassAliases {
    first_name: String,
    first_owned: bool,
    first_non_owning: Option<String>,
}

#[derive(Clone)]
enum RecordState {
    Pending(ValueStructDef),
    Ready(ValueStructDef),
}

#[derive(Clone, Copy)]
enum Position {
    Parameter,
    Return,
    Field,
}

impl Resolver<'_, '_, '_> {
    fn declaration(&mut self, declaration: &mut Declaration) -> Result<(), String> {
        match declaration {
            Declaration::Functions(functions) => {
                for function in functions {
                    self.function(function)?;
                }
            }
            Declaration::Class(class) => {
                let prefix = format!("{}::", class.name);
                for function in &mut class.constructors {
                    self.function(function)?;
                }
                for function in &mut class.methods {
                    if let Err(error) = self.function(function) {
                        let name = function
                            .name
                            .strip_prefix(&prefix)
                            .unwrap_or(&function.name);
                        if !class.lazy_members.contains(name) {
                            return Err(error);
                        }
                        class.unavailable_methods.insert(name.to_owned(), error);
                    }
                }
                class.methods.retain(|function| {
                    let name = function
                        .name
                        .strip_prefix(&prefix)
                        .unwrap_or(&function.name);
                    !class.unavailable_methods.contains_key(name)
                });
                for (field, _) in &mut class.fields {
                    if let Err(error) = self.class_field(field) {
                        if !class.lazy_members.contains(&field.name) {
                            return Err(error);
                        }
                        class.unavailable_methods.insert(field.name.clone(), error);
                    }
                }
                class
                    .fields
                    .retain(|(field, _)| !class.unavailable_methods.contains_key(&field.name));
                class.lazy_members.clear();
            }
            Declaration::Field(field) => self.class_field(field)?,
            Declaration::ValueStruct(_) | Declaration::Constant(_) => {}
        }
        Ok(())
    }

    fn function(&mut self, function: &mut Function) -> Result<(), String> {
        let context = |error| format!("C++ function '{}': {error}", function.name);
        self.ty(&mut function.result, Position::Return)
            .map_err(&context)?;
        for ty in &mut function.parameters {
            self.ty(ty, Position::Parameter).map_err(&context)?;
        }
        function.may_throw |= matches!(
            function.result,
            ValueType::ClassHandle {
                mode: HandleMode::OwnedValueReturn,
                ..
            } | ValueType::String(_)
        ) || function
            .parameters
            .iter()
            .any(|ty| matches!(ty, ValueType::String(_)));
        Ok(())
    }

    fn class_field(&mut self, field: &mut Field) -> Result<(), String> {
        if matches!(
            &field.ty,
            ValueType::Record {
                use_kind: RecordUse::ConstRef | RecordUse::MutRef,
                ..
            } | ValueType::Pointer { is_ref: true, .. }
                | ValueType::StringView { by_const_ref: true }
        ) {
            return Err(format!(
                "C++ field '{}::{}' is a reference; reference fields are unsupported",
                field.class, field.name,
            ));
        }
        self.ty(&mut field.ty, Position::Field)
            .map_err(|error| format!("C++ field '{}::{}': {error}", field.class, field.name))?;
        field.readonly |= matches!(field.ty, ValueType::ClassHandle { .. });
        if !field.readonly
            && let ValueType::ValueStruct { definition, .. } = &field.ty
        {
            field.readonly = !self.probe.value_assignable(&definition.cpp_type);
        }
        Ok(())
    }

    fn ty(&mut self, ty: &mut ValueType, position: Position) -> Result<(), String> {
        if let ValueType::String(use_kind) = ty {
            return match (position, *use_kind) {
                (Position::Parameter, RecordUse::Value | RecordUse::ConstRef)
                | (Position::Return, RecordUse::Value) => Ok(()),
                (Position::Parameter, RecordUse::MutRef) => {
                    Err("mutable std::string& parameters are unsupported".into())
                }
                (Position::Return, RecordUse::ConstRef) => {
                    *ty = ValueType::StringView { by_const_ref: true };
                    Ok(())
                }
                (Position::Return, RecordUse::MutRef) => {
                    *ty = ValueType::Pointer {
                        cpp_type: "std::string".into(),
                        is_ref: true,
                        is_const: false,
                    };
                    Ok(())
                }
                (Position::Field, _) => Err("std::string fields are unsupported".into()),
            };
        }
        let ValueType::Record {
            cpp_type,
            key,
            use_kind,
        } = ty
        else {
            return super::zeo_type(ty).map(|_| ());
        };
        let class = self.classes.get(key);
        let explicit_value = self.explicit_records.contains(key);
        if let Some(aliases) = class
            && !(*use_kind == RecordUse::Value && explicit_value)
        {
            let mode = match (position, *use_kind, aliases.first_owned) {
                (Position::Parameter, RecordUse::ConstRef, _) => Some(HandleMode::ConstRefParam),
                (Position::Parameter, RecordUse::MutRef, _) => Some(HandleMode::MutRefParam),
                (Position::Return, RecordUse::ConstRef | RecordUse::MutRef, false) => {
                    Some(HandleMode::NonOwningRefReturn)
                }
                (Position::Field, RecordUse::Value, _) => Some(HandleMode::NonOwningRefReturn),
                (Position::Return, RecordUse::Value, true) => {
                    self.probe.owned_return(cpp_type)?;
                    Some(HandleMode::OwnedValueReturn)
                }
                _ => None,
            };
            let zeo_name = match position {
                Position::Field => aliases.first_non_owning.as_ref(),
                _ => Some(&aliases.first_name),
            };
            if let (Some(mode), Some(zeo_name)) = (mode, zeo_name) {
                *ty = ValueType::ClassHandle {
                    cpp_type: cpp_type.clone(),
                    zeo_name: zeo_name.clone(),
                    mode,
                };
                return Ok(());
            }
        } else if *use_kind != RecordUse::MutRef || matches!(position, Position::Return) {
            match self.record(key, cpp_type) {
                Ok(definition) => {
                    *ty = ValueType::ValueStruct {
                        definition: Box::new(definition),
                        by_const_ref: *use_kind == RecordUse::ConstRef,
                    };
                    return Ok(());
                }
                Err(error) if *use_kind == RecordUse::Value => {
                    return Err(if matches!(position, Position::Field) {
                        format!(
                            "class field type '{cpp_type}' must be selected as a non-owning class in the same import block or be an eligible value struct: {error}"
                        )
                    } else {
                        error
                    });
                }
                Err(_) => {}
            }
        }
        if *use_kind == RecordUse::Value {
            if matches!(position, Position::Field) {
                return Err(format!(
                    "class field type '{cpp_type}' must be selected as a non-owning class in the same import block"
                ));
            }
            return Err(format!("unsupported C++ class value '{cpp_type}'"));
        }
        let is_const = *use_kind == RecordUse::ConstRef;
        *ty = ValueType::Pointer {
            cpp_type: if is_const {
                format!("const {cpp_type}")
            } else {
                cpp_type.clone()
            },
            is_ref: true,
            is_const,
        };
        Ok(())
    }

    fn record(&mut self, key: &str, cpp_type: &str) -> Result<ValueStructDef, String> {
        if !self.records.contains_key(key) {
            let inspected = self.probe.value_record(cpp_type).map(RecordState::Pending);
            self.records.insert(key.to_owned(), inspected);
        }
        match self.records[key].clone()? {
            RecordState::Ready(record) => Ok(record),
            RecordState::Pending(mut record) => {
                let result = self
                    .finish_record(&mut record)
                    .map(|()| RecordState::Ready(record.clone()));
                self.records.insert(key.to_owned(), result.clone());
                result?;
                Ok(record)
            }
        }
    }

    fn finish_record(&mut self, record: &mut ValueStructDef) -> Result<(), String> {
        if !crate::syntax::is_identifier(&record.zeo_name) {
            return Err(format!(
                "C++ value type '{}' needs a Zeo alias",
                record.cpp_type
            ));
        }
        for field in &mut record.fields {
            match &field.ty {
                ValueType::Pointer { is_ref: true, .. }
                | ValueType::Record {
                    use_kind: RecordUse::ConstRef | RecordUse::MutRef,
                    ..
                }
                | ValueType::StringView { .. }
                | ValueType::String(_) => {
                    return Err(format!(
                        "unsupported C++ value field '{}::{}'",
                        record.cpp_type, field.name
                    ));
                }
                _ => {
                    self.ty(&mut field.ty, Position::Field)?;
                    if matches!(field.ty, ValueType::ClassHandle { .. }) {
                        return Err(format!(
                            "unsupported C++ value field '{}::{}'",
                            record.cpp_type, field.name
                        ));
                    }
                }
            }
        }
        self.probe.value_layout(record)
    }
}

pub(super) fn is_value_record(probe: &ClassProbe<'_, '_>, name: &str) -> bool {
    let Ok(def) = probe.value_record(name) else {
        return false;
    };
    Resolver {
        probe,
        classes: BTreeMap::new(),
        records: BTreeMap::new(),
        explicit_records: BTreeSet::new(),
    }
    .record(&def.key, &def.cpp_type)
    .is_ok()
}

fn is_anonymous_record_member(entity: clang::Entity<'_>) -> bool {
    if !matches!(
        entity.get_kind(),
        EntityKind::UnionDecl | EntityKind::StructDecl | EntityKind::ClassDecl
    ) {
        return false;
    }
    if clang_sys::clang_Cursor_isAnonymousRecordDecl::is_loaded() {
        entity.is_anonymous_record_decl()
    } else {
        entity.is_anonymous()
            && entity
                .get_name()
                .is_none_or(|name| name.is_empty() || name.starts_with("(unnamed"))
    }
}

impl ClassProbe<'_, '_> {
    fn owned_return(&self, name: &str) -> Result<(), String> {
        let body = format!(
            "{name} zeo_cpp_owned_result();\ninline void zeo_cpp_probe() {{ (void)new {name}(zeo_cpp_owned_result()); }}"
        );
        self.with_entity(name, &body, |_| Ok(())).map_err(|error| {
            format!("C++ owned return '{name}' is not constructible from return value: {error}")
        })
    }

    fn value_assignable(&self, name: &str) -> bool {
        let body = format!(
            "#include <type_traits>\nusing zeo_cpp_probe = {name};\nstatic_assert(std::is_nothrow_assignable_v<zeo_cpp_probe&, zeo_cpp_probe>);"
        );
        self.with_entity(name, &body, |_| Ok(())).is_ok()
    }

    pub(super) fn value_record(&self, name: &str) -> Result<ValueStructDef, String> {
        let body = format!(
            "#include <type_traits>\nusing zeo_cpp_probe = {name};\nstatic_assert(std::is_class_v<zeo_cpp_probe> && std::is_trivially_copyable_v<zeo_cpp_probe> && std::is_standard_layout_v<zeo_cpp_probe>);"
        );
        self.with_entity(name, &body, |entity| self.value_definition(name, entity))
            .map_err(|error| {
                format!(
                    "C++ value type '{name}' must be trivially copyable and standard-layout with supported public fields: {error}"
                )
            })
    }

    fn value_definition(&self, name: &str, entity: Entity<'_>) -> Result<ValueStructDef, String> {
        let ty = entity
            .get_type()
            .ok_or("missing C++ value type")?
            .get_canonical_type();
        if ty.get_kind() != TypeKind::Record {
            return Err("expected a C++ struct or class".into());
        }
        let spelling = ty.get_display_name();
        let cpp_type = spelling
            .strip_prefix("const ")
            .unwrap_or(&spelling)
            .to_owned();
        let declaration = ty
            .get_declaration()
            .ok_or("missing C++ value declaration")?;
        let definition = declaration.get_definition().unwrap_or(declaration);
        let template = definition.get_template().filter(|template| {
            !definition.is_definition() || definition.get_location() == template.get_location()
        });
        let shape = template.unwrap_or(definition);
        let children = shape.get_children();
        if children
            .iter()
            .any(|child| child.get_kind() == EntityKind::BaseSpecifier)
        {
            return Err("C++ value types cannot have base classes".into());
        }
        if children.iter().copied().any(is_anonymous_record_member) {
            return Err(
                "C++ value types cannot contain anonymous union or anonymous struct members".into(),
            );
        }
        let members = children
            .into_iter()
            .filter(|child| child.get_kind() == EntityKind::FieldDecl)
            .collect::<Vec<_>>();
        if members.is_empty() {
            return Err("C++ value types must have at least one field".into());
        }
        let fields = if template.is_some() {
            self.specialized_value_fields(name, &cpp_type, &members)?
        } else {
            members
                .into_iter()
                .map(|member| {
                    let field_name = member.get_name().ok_or("unnamed C++ value field")?;
                    field(member, &format!("{cpp_type}::{field_name}"))
                })
                .collect::<Result<Vec<_>, _>>()?
        };
        for field in &fields {
            if !crate::syntax::is_identifier(&field.name) {
                return Err(format!(
                    "C++ value field '{}' is not a Zeo identifier",
                    field.name
                ));
            }
        }
        Ok(ValueStructDef {
            zeo_name: default_type_name(&cpp_type),
            key: record_key(ty),
            cpp_type,
            fields,
            location: location(shape)?,
        })
    }

    fn specialized_value_fields(
        &self,
        name: &str,
        cpp_type: &str,
        members: &[Entity<'_>],
    ) -> Result<Vec<Field>, String> {
        // Implicit specializations can expose only the primary template's dependent fields.
        // Ask Clang for concrete types and enforce public access via member lookup.
        let mut body = String::from("struct zeo_cpp_probe {\n");
        for (index, member) in members.iter().enumerate() {
            let field_name = member.get_name().ok_or("unnamed C++ value field")?;
            if member.is_bit_field() {
                return Err(format!("C++ value field '{field_name}' is a bitfield"));
            }
            let _ = writeln!(
                body,
                "using Field{index} = decltype(static_cast<{name}*>(nullptr)->{field_name});"
            );
        }
        body.push_str("};");
        self.with_entity(name, &body, |probe| {
            probe
                .get_children()
                .into_iter()
                .zip(members)
                .map(|(alias, member)| {
                    let field_name = member.get_name().ok_or("unnamed C++ value field")?;
                    let ty = alias
                        .get_type()
                        .ok_or("missing C++ value field type")?
                        .get_canonical_type();
                    Ok(Field {
                        class: cpp_type.to_owned(),
                        name: field_name,
                        ty: member
                            .get_type()
                            .and_then(|ty| super::select::pointer_sized_type(ty, *member))
                            .map_or_else(|| value_type(ty, alias), Ok)?,
                        readonly: ty.is_const_qualified(),
                        location: location(*member)?,
                    })
                })
                .collect()
        })
    }

    fn value_layout(&self, record: &ValueStructDef) -> Result<(), String> {
        let mut body =
            String::from("#include <cstdint>\n#include <cstddef>\n#include <type_traits>\n");
        super::render_cxx::value_layout(&mut body, record, &mut BTreeSet::new())?;
        body.push_str("using zeo_cpp_probe = int;");
        self.with_entity(&record.cpp_type, &body, |_| Ok(()))
            .map_err(|error| {
                format!(
                    "C++ value type '{}' cannot use its C field layout: {error}",
                    record.cpp_type
                )
            })
    }
}

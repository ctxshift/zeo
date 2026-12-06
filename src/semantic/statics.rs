use crate::aggregate::{Shape, Types};
use crate::check::{Expression, ExpressionKind as E, Program, Type};
use crate::diagnostics::Failure;
use crate::project::Project;
use crate::syntax::{Diagnostic, Visibility};
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub struct Static {
    pub name: String,
    pub symbol: String,
    pub file: usize,
    pub offset: usize,
    pub mutable: bool,
    pub visibility: Visibility,
    pub ty: Type,
    pub initializer: usize,
}

pub fn declarations(project: &Project, results: &[Type]) -> Result<Vec<Static>, Failure> {
    let functions: Vec<_> = project
        .sources
        .iter()
        .enumerate()
        .flat_map(|(file, source)| source.unit.functions.iter().map(move |f| (file, f)))
        .collect();
    let mut statics = Vec::<Static>::new();
    for (file, source) in project.sources.iter().enumerate() {
        for declaration in &source.unit.statics {
            let duplicate = statics.iter().any(|other| {
                other.name == declaration.name.text
                    && (other.file == file
                        || (project.sources[other.file].module == source.module
                            && other.visibility != Visibility::Private
                            && declaration.visibility != Visibility::Private))
            }) || functions.iter().any(|(owner, function)| {
                function.name.text == declaration.name.text
                    && (*owner == file
                        || (project.sources[*owner].module == source.module
                            && function.visibility != Visibility::Private
                            && declaration.visibility != Visibility::Private))
            });
            if duplicate {
                return Err(source.diagnostic(Diagnostic::new(
                    declaration.name.offset,
                    "duplicate static or function name",
                )));
            }
            let initializer = functions
                .iter()
                .position(|(owner, f)| *owner == file && f.name.text == declaration.initializer)
                .unwrap();
            statics.push(Static {
                name: declaration.name.text.clone(),
                symbol: crate::project::symbol(&format!(
                    "static\0{}\0{}",
                    if declaration.visibility == Visibility::Private {
                        &source.logical
                    } else {
                        &source.module
                    },
                    declaration.name.text
                )),
                file,
                offset: declaration.name.offset,
                mutable: declaration.mutable,
                visibility: declaration.visibility,
                ty: results[initializer],
                initializer,
            });
        }
    }
    Ok(statics)
}

pub fn validate(program: &Program, project: &Project) -> Result<(), Failure> {
    for value in &program.statics {
        let message = if program.types.owns_resources(value.ty)
            || program.types.contains_result(value.ty)
        {
            Some(
                "static storage cannot own resources or unhandled results; initialize and release application owners explicitly",
            )
        } else if !storage_type(&program.types, value.ty) {
            Some(
                "static storage requires plain data or checked interior primitives; references and execution storage are not supported",
            )
        } else if !value.mutable && !crate::permissions::permitted(program, &[], value.ty, true) {
            Some("shared static storage requires a type that permits concurrent shared access")
        } else {
            None
        };
        if let Some(message) = message {
            return Err(
                project.sources[value.file].diagnostic(Diagnostic::new(value.offset, message))
            );
        }
    }
    Ok(())
}

fn storage_type(types: &Types, ty: Type) -> bool {
    let Type::Aggregate(key) = ty else {
        return ty != Type::Void;
    };
    match types.get(key) {
        Shape::Interior(_)
        | Shape::Callback { .. }
        | Shape::Memory(crate::memory::Kind::RawPointer) => true,
        Shape::Sync(crate::sync::Kind::SpinLock(inner)) => storage_type(types, *inner),
        Shape::Record { fields, .. } => fields.iter().all(|f| storage_type(types, f.ty)),
        Shape::Tuple(fields) => fields.iter().all(|t| storage_type(types, *t)),
        Shape::Array { element, .. } => storage_type(types, *element),
        Shape::Enumeration { variants, .. } => variants
            .iter()
            .all(|v| v.payload.is_none_or(|t| storage_type(types, t))),
        _ => false,
    }
}

pub fn frozen(types: &Types, ty: Type) -> bool {
    let Type::Aggregate(key) = ty else {
        return true;
    };
    match types.get(key) {
        Shape::Interior(_) | Shape::Sync(crate::sync::Kind::SpinLock(_)) => false,
        Shape::Record { fields, .. } => fields.iter().all(|f| frozen(types, f.ty)),
        Shape::Tuple(fields) => fields.iter().all(|t| frozen(types, *t)),
        Shape::Array { element, .. } => frozen(types, *element),
        Shape::Enumeration { variants, .. } => variants
            .iter()
            .all(|v| v.payload.is_none_or(|t| frozen(types, t))),
        _ => true,
    }
}

/// Reports whether a checked static initializer is all zeros and lowers cleanly in O(1) BSS.
pub fn is_all_zero(expr: &Expression) -> bool {
    match &expr.kind {
        E::Bool(false) | E::Float(0) | E::PointerSentinel(0) => true,
        E::Integer(value) => value == "0",
        E::Interior(_, args) | E::Sync(crate::sync::Operation::SpinLock, args) => {
            is_all_zero(&args[0])
        }
        E::Aggregate(fields) => fields.iter().all(|(_, value)| is_all_zero(value)),
        E::Repeat(value, count) => *count == 0 || is_all_zero(value),
        E::Variant(tag, value) => *tag == 0 && value.as_deref().is_none_or(is_all_zero),
        _ => false,
    }
}

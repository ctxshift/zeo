//! The deliberately restricted, explicitly reviewed C ABI boundary.
use crate::aggregate::{Shape, Types};
use crate::check::Type;
use crate::syntax::{self, Diagnostic, Result, Token};
use std::collections::BTreeMap;

#[cfg(feature = "host")]
mod typedefs;
#[cfg(feature = "host")]
pub(crate) use typedefs::{PointerSizedInteger, pointer_sized_typedef};

impl Types {
    pub fn representation(&self, ty: Type) -> Option<syntax::Representation> {
        let Type::Aggregate(key) = ty else {
            return None;
        };
        self.definitions
            .iter()
            .find(|d| d.key == key)?
            .representation
    }

    pub fn c_scalar(ty: Type) -> bool {
        matches!(ty, Type::Bool | Type::Float(_))
            || matches!(ty, Type::Integer(i) if i.index || matches!(i.bits, 8 | 16 | 32 | 64))
    }

    pub(crate) fn peel_transparent(&self, mut ty: Type) -> Type {
        while self.is_transparent(ty) {
            let Type::Aggregate(key) = ty else {
                break;
            };
            let Shape::Record {
                fields,
                resource: false,
                ..
            } = self.get(key)
            else {
                break;
            };
            let [field] = fields.as_slice() else {
                break;
            };
            ty = field.ty;
        }
        ty
    }

    pub fn c_value(&self, ty: Type) -> bool {
        if Self::c_scalar(ty) {
            return true;
        }
        let Type::Aggregate(key) = ty else {
            return false;
        };
        match self.get(key) {
            Shape::Memory(crate::memory::Kind::RawPointer)
            | Shape::RawPtr(_)
            | Shape::Callback { .. } => true,
            Shape::Record {
                fields,
                tuple,
                resource: false,
                ..
            } => {
                if self.is_transparent(ty) {
                    fields.len() == 1 && self.c_value(fields[0].ty)
                } else {
                    self.representation(ty).is_some()
                        && !fields.is_empty()
                        && fields
                            .iter()
                            .all(|f| (*tuple || c_identifier(&f.name)) && self.c_field(f.ty))
                }
            }
            _ => false,
        }
    }

    fn c_field(&self, ty: Type) -> bool {
        if let Type::Aggregate(key) = ty
            && let Shape::Array { element, length } = self.get(key)
        {
            return *length != 0 && self.c_field(*element);
        }
        self.c_value(ty)
    }

    pub fn callback(&mut self, parameters: Vec<Type>, result: Type, token: &Token) -> Result<Type> {
        let compatible = |ty| {
            let peeled = self.peel_transparent(ty);
            Self::c_scalar(peeled)
                || matches!(peeled, Type::Aggregate(key) if matches!(self.get(key), Shape::Memory(crate::memory::Kind::RawPointer)))
        };
        if parameters.iter().any(|ty| !compatible(*ty))
            || !(result == Type::Void || compatible(result))
        {
            return Err(Diagnostic::new(
                token.offset,
                "C callbacks require scalar or RawPointer parameters and a scalar, RawPointer, or void result",
            ));
        }
        let shape = Shape::Callback { parameters, result };
        Ok(self.intern_callback(shape))
    }
}

pub fn validate(
    project: &crate::project::Project,
    types: &Types,
    declarations: &[(usize, &syntax::Function)],
    signatures: &[(Vec<Type>, Type)],
) -> std::result::Result<(), crate::diagnostics::Failure> {
    let mut symbols = BTreeMap::new();
    for ((file, function), (parameters, result)) in declarations.iter().zip(signatures) {
        if function.boundary.is_none() {
            continue;
        }
        if project.sources[*file].wit_generated {
            continue;
        }
        if project.settings.platform.requires_package_c_backend()
            && !project.sources[*file]
                .c_backends
                .available(project.settings.platform)
            && !(function.boundary == Some(syntax::Boundary::Export)
                && project
                    .sources
                    .iter()
                    .any(|source| source.c_backends.available(project.settings.platform)))
        {
            return Err(project.sources[*file].diagnostic(
                Diagnostic::new(
                    function.name.offset,
                    "C declarations on this target require package-local common-sources or wasi-sources; use WIT for component imports and exports",
                )
                .code("E0302"),
            ));
        }
        let symbol = function.link_name.as_deref().unwrap_or(&function.name.text);
        let cpp_adapter = project.sources[*file].cpp_generated
            && function.boundary == Some(syntax::Boundary::Import);
        let invalid = if function.asynchronous {
            Some("C boundaries cannot be async")
        } else if symbol == "main" || symbol.starts_with("zeo_") || !c_identifier(symbol) {
            Some("C boundary symbol is reserved")
        } else if symbols
            .insert(symbol, cpp_adapter)
            .is_some_and(|previous| !(previous && cpp_adapter))
        {
            Some("duplicate C boundary symbol across modules")
        } else if function.visibility == syntax::Visibility::Private {
            Some("C boundary declarations cannot be file-private")
        } else if parameters.iter().any(|ty| !types.c_value(*ty))
            || !(*result == Type::Void || types.c_value(*result))
        {
            Some(
                "C boundaries require ABI scalars, RawPointer, Callback, or nonempty repr(C) value records",
            )
        } else {
            None
        };
        if let Some(message) = invalid {
            return Err(
                project.sources[*file].diagnostic(Diagnostic::new(function.name.offset, message))
            );
        }
    }
    for definition in &types.definitions {
        if let Some(repr) = definition.representation {
            let Shape::Record { file, fields, .. } = &definition.shape else {
                unreachable!()
            };
            if repr.transparent {
                if fields.len() != 1 {
                    return Err(project.sources[*file].diagnostic(Diagnostic::new(
                        0,
                        "repr(transparent) requires a struct with exactly one field",
                    )));
                }
            } else if !types.c_value(Type::Aggregate(definition.key)) {
                return Err(project.sources[*file].diagnostic(Diagnostic::new(
                    0,
                    "repr(C) records require nonempty C-compatible fields without resource ownership",
                )));
            }
        }
    }
    Ok(())
}

fn c_identifier(name: &str) -> bool {
    !name.starts_with('_')
        && !matches!(
            name,
            "auto"
                | "break"
                | "case"
                | "char"
                | "const"
                | "continue"
                | "default"
                | "do"
                | "double"
                | "else"
                | "enum"
                | "extern"
                | "float"
                | "for"
                | "goto"
                | "if"
                | "inline"
                | "int"
                | "long"
                | "register"
                | "restrict"
                | "return"
                | "short"
                | "signed"
                | "sizeof"
                | "static"
                | "struct"
                | "switch"
                | "typedef"
                | "union"
                | "unsigned"
                | "void"
                | "volatile"
                | "while"
                | "bool"
                | "true"
                | "false"
        )
}

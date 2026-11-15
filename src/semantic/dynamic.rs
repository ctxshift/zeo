//! Bound runtime interfaces and their fixed, non-owning dispatch signatures.
use crate::aggregate::{Shape, Types};
use crate::check::Type;
use crate::project::Project;
use crate::syntax::{self, Diagnostic, Result, Token, TypeExpr, TypeKind, Visibility};
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub struct View {
    pub interface: String,
    pub associated: Vec<Type>,
    pub mutable: bool,
    pub methods: Vec<Method>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Method {
    pub name: String,
    pub mutable: bool,
    pub parameters: Vec<Type>,
    pub result: Type,
}

pub fn interface<'a>(
    project: &'a Project,
    file: usize,
    name: &Token,
) -> Result<(usize, &'a syntax::Interface)> {
    let matches: Vec<_> = project
        .sources
        .iter()
        .enumerate()
        .flat_map(|(owner, source)| {
            source
                .unit
                .interfaces
                .iter()
                .map(move |interface| (owner, interface))
        })
        .filter(|(owner, interface)| {
            crate::project::visible(
                project,
                file,
                *owner,
                &interface.name,
                interface.visibility,
                &name.text,
            )
        })
        .collect();
    if matches.len() != 1 {
        return Err(Diagnostic::new(
            name.offset,
            "runtime view requires one visible interface",
        ));
    }
    Ok(matches[0])
}

impl Types {
    pub fn owned_view(&self, ty: Type) -> Option<Type> {
        if let Type::Aggregate(key) = ty
            && let Shape::OwnedView(view) = self.get(key)
        {
            Some(*view)
        } else {
            None
        }
    }
    pub fn own_view(&mut self, view: Type) -> Type {
        let shape = Shape::OwnedView(view);
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
    }

    pub fn view(&self, ty: Type) -> Option<&View> {
        if let Type::Aggregate(key) = ty
            && let Shape::View(view) = self.get(key)
        {
            Some(view)
        } else {
            None
        }
    }

    pub fn resolve_view(
        &mut self,
        project: &Project,
        file: usize,
        token: &Token,
        arguments: &[TypeExpr],
    ) -> Result<Type> {
        let arguments = if arguments
            .first()
            .is_some_and(|a| a.token.text.starts_with('\''))
        {
            &arguments[1..]
        } else {
            arguments
        };
        let Some((name, associated)) = arguments.split_first() else {
            return Err(Diagnostic::new(
                token.offset,
                "View requires an interface and all associated type bindings",
            ));
        };
        let (owner, interface) = interface(project, file, &name.token)?;
        let associated = associated
            .iter()
            .map(|a| self.resolve(project, file, a))
            .collect::<Result<Vec<_>>>()?;
        let view = self.runtime_view(
            project,
            owner,
            interface,
            associated,
            token.text == "ViewMut",
            token,
        )?;
        Ok(if token.text == "OwnedView" {
            self.own_view(view)
        } else {
            view
        })
    }

    pub fn runtime_view(
        &mut self,
        project: &Project,
        owner: usize,
        interface: &syntax::Interface,
        associated: Vec<Type>,
        mutable: bool,
        token: &Token,
    ) -> Result<Type> {
        if associated.len() != interface.types.len()
            || associated.iter().any(|ty| {
                *ty == Type::Void || self.carries_borrow(*ty) || self.contains_result(*ty)
            })
        {
            return Err(Diagnostic::new(
                token.offset,
                "runtime view requires every associated type bound to a non-borrowing value",
            ));
        }
        let mut methods = Vec::new();
        for method in &interface.methods {
            let Some((_, receiver)) = method.parameters.first() else {
                continue;
            };
            let TypeKind::Reference {
                inner,
                mutable: exclusive,
                ..
            } = &receiver.kind
            else {
                continue;
            };
            if inner.token.text != "Self" || (*exclusive && !mutable) || !method.generics.is_empty()
            {
                continue;
            }
            let mut types: Vec<_> = method.parameters[1..]
                .iter()
                .map(|(_, ty)| ty.clone())
                .chain([method.result.clone()])
                .collect();
            if !types
                .iter_mut()
                .all(|ty| bind(project, owner, ty, interface, &associated))
            {
                continue;
            }
            let mut resolved = types
                .iter()
                .map(|ty| self.resolve(project, owner, ty))
                .collect::<Result<Vec<_>>>()?;
            let result = resolved.pop().unwrap();
            if resolved.contains(&Type::Void)
                || resolved.iter().any(|ty| {
                    self.carries_borrow(*ty)
                        || self.owns_resources(*ty)
                        || self.contains_result(*ty)
                })
                || self.owns_resources(result)
                || self.contains_result(result)
            {
                continue;
            }
            methods.push(Method {
                name: method.name.text.clone(),
                mutable: *exclusive,
                parameters: resolved,
                result,
            });
        }
        let source = &project.sources[owner];
        let identity = if interface.visibility == Visibility::Private {
            &source.logical
        } else {
            &source.module
        };
        let view = View {
            interface: format!("{identity}::{}", interface.name.text),
            associated,
            mutable,
            methods,
        };
        let shape = Shape::View(view);
        Ok(self.insert(&serde_json::to_vec(&shape).unwrap(), shape))
    }
}

fn bind(
    project: &Project,
    file: usize,
    ty: &mut TypeExpr,
    interface: &syntax::Interface,
    associated: &[Type],
) -> bool {
    if matches!(ty.token.text.as_str(), "View" | "ViewMut" | "OwnedView")
        && Types::builtin_generic(project, file, &ty.token.text)
    {
        return false;
    }
    if ty.token.text == "Self" {
        return false;
    }
    if let Some(name) = ty.token.text.strip_prefix("Self.") {
        let Some(index) = interface.types.iter().position(|a| a.name.text == name) else {
            return false;
        };
        ty.kind = TypeKind::Resolved(associated[index]);
        return true;
    }
    match &mut ty.kind {
        TypeKind::Applied(args) | TypeKind::Tuple(args) => args
            .iter_mut()
            .all(|ty| bind(project, file, ty, interface, associated)),
        TypeKind::Reference { inner, .. } | TypeKind::Array(inner, _) => {
            bind(project, file, inner, interface, associated)
        }
        _ => true,
    }
}

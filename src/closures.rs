//! Concrete closure environments bind leading parameters of a checked function.
use crate::aggregate::{Shape, Types};
use crate::check::Type;
use crate::project::{Project, visible};
use crate::syntax::{Diagnostic, Result, Token, TypeExpr};
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub struct Closure {
    pub function: String,
    pub captures: Vec<Type>,
    pub parameters: Vec<Type>,
    pub result: Type,
}

impl Types {
    pub fn closure(&self, ty: Type) -> Option<&Closure> {
        if let Type::Aggregate(key) = ty
            && let Shape::Closure(closure) = self.get(key)
        {
            Some(closure)
        } else {
            None
        }
    }
    pub fn closure_type(
        &mut self,
        project: &Project,
        file: usize,
        name: &Token,
        count: usize,
    ) -> Result<Type> {
        let candidates: Vec<_> = project
            .sources
            .iter()
            .enumerate()
            .flat_map(|(owner, source)| source.unit.functions.iter().map(move |f| (owner, f)))
            .filter(|(owner, f)| visible(project, file, *owner, &f.name, f.visibility, &name.text))
            .collect();
        let [(owner, function)] = candidates.as_slice() else {
            return Err(Diagnostic::new(
                name.offset,
                "closure requires one visible concrete function",
            ));
        };
        if function.asynchronous
            || function.boundary.is_some()
            || !function.generics.is_empty()
            || count > function.parameters.len()
        {
            return Err(Diagnostic::new(
                name.offset,
                "closure requires a native concrete function and valid capture count",
            ));
        }
        let identity = format!(
            "{}::{}",
            project.sources[*owner].logical, function.name.text
        );
        if self.resolving_closures.contains(&identity) {
            return Err(Diagnostic::new(
                name.offset,
                "recursive closure signatures are not supported",
            ));
        }
        self.resolving_closures.push(identity.clone());
        let result = (|| {
            let mut parameters = function
                .parameters
                .iter()
                .map(|(_, ty)| self.resolve(project, *owner, ty))
                .collect::<Result<Vec<_>>>()?;
            let result = self.resolve(project, *owner, &function.result)?;
            if self.carries_borrow(result) {
                return Err(Diagnostic::new(
                    name.offset,
                    "closure bodies returning borrowed values are not supported yet",
                ));
            }
            let remaining = parameters.split_off(count);
            if parameters
                .iter()
                .any(|ty| self.contains_result(*ty) || *ty == Type::Void)
            {
                return Err(Diagnostic::new(
                    name.offset,
                    "closure captures cannot contain void or pending Results",
                ));
            }
            let shape = Shape::Closure(Closure {
                function: identity,
                captures: parameters,
                parameters: remaining,
                result,
            });
            Ok(self.insert(&serde_json::to_vec(&shape).unwrap(), shape))
        })();
        self.resolving_closures.pop();
        result
    }
    pub fn resolve_closure(
        &mut self,
        project: &Project,
        file: usize,
        token: &Token,
        arguments: &[TypeExpr],
    ) -> Result<Type> {
        let arguments = if arguments
            .first()
            .is_some_and(|arg| arg.token.text.starts_with('\''))
        {
            &arguments[1..]
        } else {
            arguments
        };
        let [function, count] = arguments else {
            return Err(Diagnostic::new(
                token.offset,
                "Closure requires a function and capture count",
            ));
        };
        let count = crate::aggregate::length(&count.token, project.settings.pointer_bits)?;
        self.closure_type(project, file, &function.token, count)
    }
}

//! Unstarted task values and explicit, stable execution storage.
use crate::aggregate::{Shape, Types};
use crate::check::Type;
use crate::project::{Project, visible};
use crate::syntax::{Diagnostic, Result, Token, TypeExpr};
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub struct Task {
    pub function: String,
    pub parameters: Vec<Type>,
    pub result: Type,
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Value,
    Storage,
    Running,
    WorkerStorage,
    Worker,
}
impl Kind {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "Task" => Some(Self::Value),
            "TaskStorage" => Some(Self::Storage),
            "RunningTask" => Some(Self::Running),
            "CpuStorage" => Some(Self::WorkerStorage),
            "CpuTask" => Some(Self::Worker),
            _ => None,
        }
    }
}
#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Operation {
    Storage,
    Start,
    Poll,
    Run,
    Discard,
}

impl Types {
    pub fn task(&self, ty: Type) -> Option<(Kind, &Task)> {
        if let Type::Aggregate(key) = ty
            && let Shape::Task { kind, task } = self.get(key)
        {
            Some((*kind, task))
        } else if let Type::Aggregate(key) = ty {
            self.abstract_tasks
                .get(&key)
                .map(|task| (Kind::Value, task))
        } else {
            None
        }
    }
    pub fn task_kind(&mut self, kind: Kind, task: Task) -> Type {
        let shape = Shape::Task { kind, task };
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
    }
    pub fn task_type(
        &mut self,
        project: &Project,
        file: usize,
        name: &Token,
        kind: Kind,
    ) -> Result<Type> {
        if matches!(kind, Kind::Worker | Kind::WorkerStorage) && !project.settings.atomic32 {
            return Err(Diagnostic::new(
                name.offset,
                "worker executor requires lock-free 32-bit atomics",
            ));
        }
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
                "task requires one visible async function",
            ));
        };
        if !function.asynchronous || function.boundary.is_some() || !function.generics.is_empty() {
            return Err(Diagnostic::new(
                name.offset,
                "task requires a concrete native async function",
            ));
        }
        let identity = format!(
            "{}::{}",
            project.sources[*owner].logical, function.name.text
        );
        if self.resolving_tasks.contains(&identity) {
            return Err(Diagnostic::new(
                name.offset,
                "recursive task signatures are not supported",
            ));
        }
        self.resolving_tasks.push(identity.clone());
        let result = (|| {
            let parameters = function
                .parameters
                .iter()
                .map(|(_, ty)| self.resolve(project, *owner, ty))
                .collect::<Result<Vec<_>>>()?;
            if parameters.iter().any(|ty| self.contains_result(*ty)) {
                return Err(Diagnostic::new(
                    name.offset,
                    "task captures cannot contain pending Results in this slice",
                ));
            }
            let result = self.resolve(project, *owner, &function.result)?;
            if self.carries_borrow(result) {
                return Err(Diagnostic::new(
                    name.offset,
                    "async results cannot borrow in this slice",
                ));
            }
            Ok(self.task_kind(
                kind,
                Task {
                    function: identity,
                    parameters,
                    result,
                },
            ))
        })();
        self.resolving_tasks.pop();
        result
    }
    pub fn resolve_task(
        &mut self,
        project: &Project,
        file: usize,
        token: &Token,
        arguments: &[TypeExpr],
        kind: Kind,
    ) -> Result<Type> {
        let arguments = if arguments
            .first()
            .is_some_and(|a| a.token.text.starts_with('\''))
        {
            &arguments[1..]
        } else {
            arguments
        };
        let [function] = arguments else {
            return Err(Diagnostic::new(
                token.offset,
                "task type requires one async function",
            ));
        };
        self.task_type(project, file, &function.token, kind)
    }
    pub fn completion_obligation(&self, ty: Type) -> bool {
        let Type::Aggregate(key) = ty else {
            return false;
        };
        match self.get(key) {
            Shape::Task {
                kind: Kind::Running | Kind::Worker,
                ..
            } => true,
            Shape::Sync(kind) => matches!(
                kind,
                crate::sync::Kind::MutexGuard(_)
                    | crate::sync::Kind::RwReadGuard(_)
                    | crate::sync::Kind::RwWriteGuard(_)
                    | crate::sync::Kind::SpinGuard(_)
                    | crate::sync::Kind::ScopedThread(_)
            ),
            Shape::Task {
                kind: Kind::Value,
                task,
            } => task
                .parameters
                .iter()
                .any(|ty| self.completion_obligation(*ty)),
            Shape::Record { fields, .. } => fields.iter().any(|f| self.completion_obligation(f.ty)),
            Shape::Tuple(fields) => fields.iter().any(|ty| self.completion_obligation(*ty)),
            Shape::Array { element, length } => *length > 0 && self.completion_obligation(*element),
            Shape::Enumeration { variants, .. } => variants
                .iter()
                .any(|v| v.payload.is_some_and(|t| self.completion_obligation(t))),
            Shape::Closure(c) => c.captures.iter().any(|t| self.completion_obligation(*t)),
            _ => false,
        }
    }
}

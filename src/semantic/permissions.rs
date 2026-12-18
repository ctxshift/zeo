//! Built-in transfer contracts, independent of generated C representation.
use crate::aggregate::Shape;
use crate::check::{Expression, ExpressionKind as E, Program, Statement as S, Type};
use crate::diagnostics::Failure;
use crate::project::Project;
use crate::syntax::Diagnostic;

pub fn permitted(program: &Program, tasks: &[bool], ty: Type, shared: bool) -> bool {
    let Type::Aggregate(key) = ty else {
        return true;
    };
    let check = |ty| permitted(program, tasks, ty, shared);
    match program.types.get(key) {
        Shape::Interior(kind) => !shared || kind.is_atomic(),
        Shape::Sync(kind) => match *kind {
            crate::sync::Kind::Mutex | crate::sync::Kind::RwLock | crate::sync::Kind::Condvar => {
                true
            }
            crate::sync::Kind::Thread => !shared,
            crate::sync::Kind::MutexValue(inner) | crate::sync::Kind::SpinLock(inner) => {
                permitted(program, tasks, inner, false)
            }
            crate::sync::Kind::RwLockValue(inner) => {
                permitted(program, tasks, inner, false)
                    && (!shared || permitted(program, tasks, inner, true))
            }
            crate::sync::Kind::Arc(inner) => {
                permitted(program, tasks, inner, false) && permitted(program, tasks, inner, true)
            }
            crate::sync::Kind::JoinHandle(result) => {
                !shared && permitted(program, tasks, result, false)
            }
            crate::sync::Kind::MutexGuard(_)
            | crate::sync::Kind::RwReadGuard(_)
            | crate::sync::Kind::RwWriteGuard(_)
            | crate::sync::Kind::SpinGuard(_)
            | crate::sync::Kind::ScopedThread(_) => false,
        },
        Shape::HostOs(kind) => match *kind {
            crate::host_os::Kind::File => !shared,
            crate::host_os::Kind::MappedFile | crate::host_os::Kind::DynLib => true,
        },
        Shape::Net(_) | Shape::Cancellation(crate::cancellation::Kind::Source) => !shared,
        Shape::Record { local, fields, .. } => !local && fields.iter().all(|f| check(f.ty)),
        Shape::Tuple(fields) => fields.iter().all(|t| check(*t)),
        Shape::Array { element, length } => *length == 0 || check(*element),
        Shape::Enumeration { variants, .. } => variants.iter().all(|v| v.payload.is_none_or(check)),
        Shape::Reference { inner, mutable } => {
            permitted(program, tasks, *inner, shared || !mutable)
        }
        Shape::Memory(kind) => {
            matches!(
                *kind,
                crate::memory::Kind::Text | crate::memory::Kind::SendRawPtr
            )
        }
        Shape::Closure(c) => {
            c.captures.iter().all(|t| check(*t)) && permitted(program, tasks, c.result, false)
        }
        Shape::Task {
            kind: crate::tasks::Kind::Value,
            task,
        } => {
            task.parameters.iter().all(|t| check(*t))
                && program
                    .functions
                    .iter()
                    .position(|f| {
                        f.task.is_some_and(|t| {
                            program.types.task(t).unwrap().1.function == task.function
                        })
                    })
                    .is_some_and(|id| tasks[id])
        }
        Shape::Callback { .. } => true,
        Shape::Object {
            kind: crate::memory::objects::Kind::Vector,
            element,
        } => check(*element),
        // These primitives have local or unknown foreign synchronization contracts.
        Shape::Cancellation(crate::cancellation::Kind::Token)
        | Shape::Object { .. }
        | Shape::Slice { .. }
        | Shape::SmallCString(_)
        | Shape::RawPtr(_)
        | Shape::Map { .. }
        | Shape::View(_)
        | Shape::OwnedView(_)
        | Shape::Task { .. } => false,
    }
}

pub fn infer(program: &Program) -> Vec<bool> {
    let mut permissions = vec![true; program.functions.len()];
    loop {
        let mut changed = false;
        for (id, function) in program.functions.iter().enumerate() {
            if function.task.is_none() || !permissions[id] {
                continue;
            }
            let mut types = function
                .parameters
                .iter()
                .map(|(_, ty)| *ty)
                .collect::<Vec<_>>();
            types.push(function.result);
            walk(&function.body, &mut |event| match event {
                Event::Type(ty) => types.push(ty),
                Event::Expression(_) => {}
            });
            if !types
                .iter()
                .all(|ty| permitted(program, &permissions, *ty, false))
            {
                permissions[id] = false;
                changed = true;
            }
        }
        if !changed {
            return permissions;
        }
    }
}

pub fn validate(program: &mut Program, project: &Project) -> Result<(), Failure> {
    let permissions = infer(program);
    for (function, allowed) in program.functions.iter_mut().zip(&permissions) {
        function.transfer = *allowed;
    }
    for (id, function) in program.functions.iter().enumerate() {
        if function.portable && !permissions[id] {
            return Err(project.sources[function.file].diagnostic(Diagnostic::new(
                function.offset,
                "portable async function contains thread-affine captures, results, or frame values",
            )));
        }
        let mut error = None;
        walk(&function.body, &mut |event| {
            if let Event::Expression(Expression {
                kind: E::Cpu(crate::cpu::Operation::Start, args, offset),
                ..
            }) = event
                && !permitted(program, &permissions, args[1].ty, false)
            {
                error = Some(Diagnostic::new(
                    *offset,
                    "worker input is thread-affine and cannot transfer between threads",
                ));
            }

            if let Event::Expression(Expression {
                kind: E::Sync(crate::sync::Operation::SpawnClosure { offset, .. }, args),
                ..
            }) = event
                && !permitted(program, &permissions, args[0].ty, false)
            {
                error = Some(Diagnostic::new(
                    *offset,
                    "thread closure is thread-affine and cannot transfer between threads",
                ));
            }

            if let Event::Expression(Expression {
                kind: E::Permission {
                    shared, ty, offset, ..
                },
                ..
            }) = event
                && !permitted(program, &permissions, *ty, *shared)
            {
                error = Some(Diagnostic::new(
                    *offset,
                    if *shared {
                        "value does not permit concurrent shared access"
                    } else {
                        "value is thread-affine and cannot transfer between threads"
                    },
                ));
            }
        });
        if let Some(error) = error {
            return Err(project.sources[function.file].diagnostic(error));
        }
    }
    Ok(())
}

enum Event<'a> {
    Type(Type),
    Expression(&'a Expression),
}
fn walk<'a>(statements: &'a [S], visit: &mut impl FnMut(Event<'a>)) {
    for statement in statements {
        match statement {
            S::Local(_, value) | S::Expression(value) => expression(value, visit),
            S::Uninitialized(_, ty) => visit(Event::Type(*ty)),
            S::Return { value, cleanup, .. } => {
                if let Some(value) = value {
                    expression(value, visit);
                }
                walk(&cleanup.normal, visit);
                walk(&cleanup.error, visit);
            }
            S::If(value, yes, no) => {
                expression(value, visit);
                walk(yes, visit);
                walk(no, visit);
            }
            S::While {
                condition, body, ..
            } => {
                expression(condition, visit);
                walk(body, visit);
            }
            S::For {
                start, end, body, ..
            } => {
                expression(start, visit);
                expression(end, visit);
                walk(body, visit);
            }
            S::Block(body) | S::Unsafe(body) => walk(body, visit),
            S::Match { value, arms, .. } => {
                expression(value, visit);
                for arm in arms {
                    for (_, _, ty) in &arm.bindings {
                        visit(Event::Type(*ty));
                    }
                    if let Some(guard) = &arm.guard {
                        expression(guard, visit);
                    }
                    walk(&arm.body, visit);
                }
            }
            S::Break(_) | S::Continue(_) | S::VerificationBarrier(..) => {}
        }
    }
}
fn expression<'a>(value: &'a Expression, visit: &mut impl FnMut(Event<'a>)) {
    visit(Event::Type(value.ty));
    visit(Event::Expression(value));
    match &value.kind {
        E::Permission { value, .. }
        | E::Await(value)
        | E::BorrowView(value)
        | E::ReleaseView(value)
        | E::Not(value)
        | E::Reference(value, _)
        | E::Discard(value)
        | E::TestExpect(value, _)
        | E::Unary(_, value)
        | E::Repeat(value, _)
        | E::Field(value, _)
        | E::Borrow(value)
        | E::BorrowTemp(value)
        | E::OrderTest(_, value)
        | E::Deref(value)
        | E::Comptime(value, _)
        | E::Convert(_, _, value)
        | E::ConvertedLiteral(_, value, _, _) => expression(value, visit),
        E::View { data, .. } | E::OwnView { data, .. } => expression(data, visit),
        E::DynamicCall {
            view, arguments, ..
        } => {
            expression(view, visit);
            for a in arguments {
                expression(a, visit);
            }
        }
        E::ClosureCall {
            environment,
            arguments,
            ..
        } => {
            expression(environment, visit);
            for a in arguments {
                expression(a, visit);
            }
        }
        E::CallbackCall { callee, arguments } => {
            expression(callee, visit);
            for a in arguments {
                expression(a, visit);
            }
        }
        E::Cpu(_, args, _)
        | E::Interior(_, args)
        | E::ScopedTasks(args)
        | E::TaskCreate(_, args)
        | E::Cancellation(_, args)
        | E::Sync(_, args)
        | E::HostOs(_, args)
        | E::Net(_, args)
        | E::Task(_, args)
        | E::Closure(args)
        | E::Call(_, args)
        | E::Numeric(_, args)
        | E::Memory(_, args) => {
            for a in args {
                expression(a, visit);
            }
        }
        E::Binary(_, a, b)
        | E::Assign(a, b)
        | E::CompoundAssign(_, a, b)
        | E::Index(a, b, _)
        | E::SliceIndex(a, b)
        | E::RawPtrIndex(a, b) => {
            expression(a, visit);
            expression(b, visit);
        }
        E::Aggregate(fields) => {
            for (_, v) in fields {
                expression(v, visit);
            }
        }
        E::Variant(_, value) => {
            if let Some(value) = value {
                expression(value, visit);
            }
        }
        E::If {
            condition, yes, no, ..
        } => {
            expression(condition, visit);
            walk(&yes.statements, visit);
            if let Some(tail) = &yes.tail {
                expression(tail, visit);
            }
            walk(&yes.cleanup, visit);
            walk(&no.statements, visit);
            if let Some(tail) = &no.tail {
                expression(tail, visit);
            }
            walk(&no.cleanup, visit);
        }
        E::Match { value, arms, .. } => {
            expression(value, visit);
            for arm in arms {
                for (_, _, ty) in &arm.bindings {
                    visit(Event::Type(*ty));
                }
                if let Some(guard) = &arm.guard {
                    expression(guard, visit);
                }
                walk(&arm.body, visit);
                if let Some(tail) = &arm.tail {
                    expression(tail, visit);
                }
                walk(&arm.cleanup, visit);
            }
        }
        E::Try(value, ty, cleanup, _) => {
            expression(value, visit);
            visit(Event::Type(*ty));
            walk(cleanup, visit);
        }
        E::FunctionPointer(_)
        | E::PointerSentinel(_)
        | E::Bool(_)
        | E::Integer(_)
        | E::Float(_)
        | E::String(_)
        | E::Void
        | E::Local(_)
        | E::Yield
        | E::Static(_) => {}
    }
}

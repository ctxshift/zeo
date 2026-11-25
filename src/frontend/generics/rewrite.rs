use super::{
    A, Diagnostic, E, Environment, Expansion, Expression, Function, Project, Result, S, TypeExpr,
    TypeKind, renamed, syntax, visible,
};
use crate::check::Type;
use std::collections::HashMap;

pub(super) fn ty(
    value: &mut TypeExpr,
    env: &Environment,
    project: &Project,
    file: usize,
) -> Result<()> {
    ty_inner(value, env, project, file, true)
}

pub(super) fn ty_preserving_abstract_values(
    value: &mut TypeExpr,
    env: &Environment,
    project: &Project,
    file: usize,
) -> Result<()> {
    ty_inner(value, env, project, file, false)
}

fn dummy_comptime_value(ty: &TypeExpr) -> String {
    if ty.token.text == "bool" {
        "false".into()
    } else {
        "1".into()
    }
}

pub(super) fn substitute_abstract_values_in(
    value: &mut TypeExpr,
    env: &Environment,
    project: &Project,
    file: usize,
) {
    match &mut value.kind {
        TypeKind::Applied(values) => {
            if is_small_c_string(project, file, &value.token)
                && let Some(capacity) = values.last_mut()
                && matches!(capacity.kind, TypeKind::Name)
                && let Some(constant) = env.constants.get(&capacity.token.text)
            {
                capacity.token.text = dummy_comptime_value(&constant.ty);
            }
            for arg in values {
                if matches!(arg.kind, TypeKind::Name)
                    && let Some(expected_ty) = env.value_types.get(&arg.token.text)
                {
                    arg.token.text = dummy_comptime_value(expected_ty);
                } else {
                    substitute_abstract_values_in(arg, env, project, file);
                }
            }
        }
        TypeKind::Tuple(values) => {
            for arg in values {
                substitute_abstract_values_in(arg, env, project, file);
            }
        }
        TypeKind::Reference { inner, .. } => {
            substitute_abstract_values_in(inner, env, project, file);
        }
        TypeKind::Array(inner, size) => {
            substitute_abstract_values_in(inner, env, project, file);
            if let Some(expected_ty) = env.value_types.get(&size.text) {
                size.text = dummy_comptime_value(expected_ty);
            }
        }
        TypeKind::Name | TypeKind::Resolved(_) => {}
    }
}

fn is_small_c_string(project: &Project, file: usize, token: &syntax::Token) -> bool {
    token.text == "SmallCString"
        && crate::aggregate::Types::builtin_generic(project, file, &token.text)
}

fn ty_inner(
    value: &mut TypeExpr,
    env: &Environment,
    project: &Project,
    file: usize,
    subst_abstract_values: bool,
) -> Result<()> {
    if matches!(value.kind, TypeKind::Name)
        && let Some(replacement) = env.types.get(&value.token.text)
    {
        if let Some((owner, token)) = env.type_origins.get(&value.token.text) {
            project.record_symbol(
                file,
                &value.token,
                (*owner, token),
                crate::symbols::SymbolKind::Type,
                format!("type {}", token.text),
            );
        }
        *value = TypeExpr {
            token: value.token.clone(),
            kind: replacement.kind.clone(),
        };
        return Ok(());
    }
    match &mut value.kind {
        TypeKind::Applied(values) => {
            if is_small_c_string(project, file, &value.token)
                && let Some(capacity) = values.last_mut()
                && matches!(capacity.kind, TypeKind::Name)
            {
                let associated = env.constants.get(&capacity.token.text);
                let declared = associated
                    .map(|constant| &constant.ty)
                    .or_else(|| env.value_types.get(&capacity.token.text));
                if declared.is_some_and(|ty| ty.token.text != "usize") {
                    return Err(Diagnostic::new(
                        capacity.token.offset,
                        "SmallCString capacity must have type usize",
                    ));
                }
                if let Some(constant) = associated {
                    if let Some(expression) = &constant.value {
                        capacity.token.text.clone_from(&expression.token.text);
                    } else if subst_abstract_values {
                        capacity.token.text = dummy_comptime_value(&constant.ty);
                    }
                }
            }
            for arg in values {
                if matches!(arg.kind, TypeKind::Name) {
                    if let Some(val) = env.values.get(&arg.token.text) {
                        arg.token.text.clone_from(&val.token.text);
                        continue;
                    }
                    if subst_abstract_values
                        && let Some(expected_ty) = env.value_types.get(&arg.token.text)
                    {
                        arg.token.text = dummy_comptime_value(expected_ty);
                        continue;
                    }
                }
                ty_inner(arg, env, project, file, subst_abstract_values)?;
            }
        }
        TypeKind::Tuple(values) => {
            for arg in values {
                ty_inner(arg, env, project, file, subst_abstract_values)?;
            }
        }
        TypeKind::Reference { inner, .. } => {
            ty_inner(inner, env, project, file, subst_abstract_values)?;
        }
        TypeKind::Array(inner, size) => {
            ty_inner(inner, env, project, file, subst_abstract_values)?;
            if let Some(val) = env.values.get(&size.text) {
                size.text.clone_from(&val.token.text);
            } else if subst_abstract_values
                && let Some(expected_ty) = env.value_types.get(&size.text)
            {
                size.text = dummy_comptime_value(expected_ty);
            }
        }
        _ => {}
    }
    Ok(())
}

pub(super) fn signature(
    function: &mut Function,
    env: &Environment,
    project: &Project,
    file: usize,
) -> Result<()> {
    for (_, value) in &mut function.parameters {
        ty(value, env, project, file)?;
    }
    ty(&mut function.result, env, project, file)
}

struct Locals {
    scopes: Vec<HashMap<String, Option<crate::constants::Data>>>,
    defer_unknown_calls: bool,
}

impl Locals {
    fn with_deferred_calls<T>(
        &mut self,
        defer: bool,
        action: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let previous = self.defer_unknown_calls;
        self.defer_unknown_calls |= defer;
        let result = action(self);
        self.defer_unknown_calls = previous;
        result
    }
}

fn local_scalar(
    project: &Project,
    file: usize,
    env: &Environment,
    locals: &Locals,
    name: &str,
) -> crate::constants::ScalarBinding {
    if let Some(entry) = locals.scopes.iter().rev().find_map(|scope| scope.get(name)) {
        return Some(entry.clone());
    }
    let literal = if let Some(value) = env.values.get(name) {
        Some(value)
    } else if env.value_types.contains_key(name) {
        None
    } else {
        env.constants.get(name)?.value.as_ref()
    };
    Some(literal.and_then(|value| {
        crate::constants::try_eval_comptime_scalar_with(project, file, value, &|_| None)
            .ok()
            .flatten()
    }))
}

fn with_scope<T>(locals: &mut Locals, action: impl FnOnce(&mut Locals) -> Result<T>) -> Result<T> {
    locals.scopes.push(HashMap::new());
    let result = action(locals);
    locals.scopes.pop();
    result
}

impl Expansion {
    fn try_eval_rewrite_comptime_bool(
        &self,
        file: usize,
        condition: &Expression,
        env: &Environment,
        locals: &Locals,
    ) -> Result<Option<bool>> {
        crate::constants::try_eval_comptime_bool_with(&self.project, file, condition, &|name| {
            local_scalar(&self.project, file, env, locals, name)
        })
    }

    fn try_eval_rewrite_comptime_scalar(
        &self,
        file: usize,
        expression: &Expression,
        annotation: Option<&TypeExpr>,
        env: &Environment,
        locals: &Locals,
    ) -> Option<crate::constants::Data> {
        use crate::constants::Data;
        let data = crate::constants::try_eval_comptime_scalar_with(
            &self.project,
            file,
            expression,
            &|name| local_scalar(&self.project, file, env, locals, name),
        )
        .ok()
        .flatten()?;
        if let Some(annotation) = annotation {
            let ty = Type::parse(&annotation.token, self.project.settings.pointer_bits).ok()?;
            match (&data, ty) {
                (Data::Bool(_), Type::Bool) => {}
                (Data::Integer(value), Type::Integer(ty)) => {
                    crate::check::integer(&value.to_string(), annotation.token.offset, ty).ok()?;
                }
                _ => return None,
            }
        }
        Some(data)
    }

    pub(super) fn rewrite_ty(
        &mut self,
        file: usize,
        value: &mut TypeExpr,
        env: &Environment,
    ) -> Result<()> {
        ty_preserving_abstract_values(value, env, &self.project, file)?;
        self.check_type_bounds(file, value, env)?;
        if self.abstract_mode {
            substitute_abstract_values_in(value, env, &self.project, file);
        }
        Ok(())
    }

    pub(super) fn rewrite_signature(
        &mut self,
        file: usize,
        function: &mut Function,
        env: &Environment,
    ) -> Result<()> {
        for (_, value) in &mut function.parameters {
            self.rewrite_ty(file, value, env)?;
        }
        self.rewrite_ty(file, &mut function.result, env)?;
        Ok(())
    }

    pub(super) fn rewrite_function(
        &mut self,
        file: usize,
        function: &mut Function,
        env: &Environment,
    ) -> Result<()> {
        function.methods = if self.abstract_mode {
            env.candidates.clone()
        } else {
            Vec::new()
        };
        self.rewrite_signature(file, function, env)?;
        let mut locals = Locals {
            scopes: vec![
                function
                    .parameters
                    .iter()
                    .map(|(name, _)| (name.text.clone(), None))
                    .collect(),
            ],
            defer_unknown_calls: false,
        };
        self.statements(file, &mut function.body, env, &mut locals)
    }

    fn statements(
        &mut self,
        file: usize,
        statements: &mut [S],
        env: &Environment,
        locals: &mut Locals,
    ) -> Result<()> {
        for statement in statements {
            match statement {
                S::Local {
                    name,
                    ty: annotation,
                    value,
                    mutable,
                } => {
                    if env.types.contains_key(&name.text)
                        || env.value_types.contains_key(&name.text)
                    {
                        return Err(Diagnostic::new(
                            name.offset,
                            "local binding cannot shadow a generic parameter",
                        ));
                    }
                    let entry = if *mutable {
                        None
                    } else {
                        value.as_ref().and_then(|expression| {
                            self.try_eval_rewrite_comptime_scalar(
                                file,
                                expression,
                                annotation.as_ref(),
                                env,
                                locals,
                            )
                        })
                    };
                    if let Some(annotation) = annotation {
                        self.rewrite_ty(file, annotation, env)?;
                    }
                    if let Some(value) = value {
                        self.expression(file, value, env, locals)?;
                    }
                    locals
                        .scopes
                        .last_mut()
                        .expect("active rewrite scope")
                        .insert(name.text.clone(), entry);
                }
                S::Return(_, value) => {
                    if let Some(value) = value {
                        self.expression(file, value, env, locals)?;
                    }
                }
                S::TailReturn(_, value) => {
                    self.expression(file, value, env, locals)?;
                }
                S::If {
                    comptime,
                    condition,
                    yes,
                    no,
                } => {
                    let taken = if *comptime {
                        self.try_eval_rewrite_comptime_bool(file, condition, env, locals)?
                    } else {
                        None
                    };
                    if let Some(taken) = taken {
                        let mut chosen = if taken {
                            std::mem::take(yes)
                        } else {
                            std::mem::take(no)
                        };
                        with_scope(locals, |locals| {
                            self.statements(file, &mut chosen, env, locals)
                        })?;
                        *statement = S::Block(chosen);
                        continue;
                    }
                    self.expression(file, condition, env, locals)?;
                    locals.with_deferred_calls(self.abstract_mode && *comptime, |locals| {
                        with_scope(locals, |locals| self.statements(file, yes, env, locals))?;
                        with_scope(locals, |locals| self.statements(file, no, env, locals))
                    })?;
                }
                S::While(_, condition, body) => {
                    self.expression(file, condition, env, locals)?;
                    with_scope(locals, |locals| self.statements(file, body, env, locals))?;
                }
                S::For {
                    var,
                    start,
                    end,
                    body,
                    ..
                } => {
                    self.expression(file, start, env, locals)?;
                    self.expression(file, end, env, locals)?;
                    with_scope(locals, |locals| {
                        locals
                            .scopes
                            .last_mut()
                            .expect("active loop scope")
                            .insert(var.text.clone(), None);
                        self.statements(file, body, env, locals)
                    })?;
                }
                S::Block(body) | S::Unsafe(body) | S::Defer { body, .. } => {
                    with_scope(locals, |locals| self.statements(file, body, env, locals))?;
                }
                S::Expression(value) => self.expression(file, value, env, locals)?,
                S::Match { value, arms, .. } => {
                    self.expression(file, value, env, locals)?;
                    for arm in arms {
                        self.match_arm(file, arm, env, locals)?;
                    }
                }
                S::Break(_, _) | S::Continue(_, _) => {}
            }
        }
        Ok(())
    }

    fn match_arm(
        &mut self,
        file: usize,
        arm: &mut syntax::Arm,
        env: &Environment,
        locals: &mut Locals,
    ) -> Result<()> {
        with_scope(locals, |locals| {
            let bindings: Vec<_> = match &arm.bindings {
                syntax::PatternBindings::Unit => Vec::new(),
                syntax::PatternBindings::Tuple(names) => names.iter().collect(),
                syntax::PatternBindings::Record(fields) => {
                    fields.iter().map(|(_, name)| name).collect()
                }
            };
            for name in bindings {
                if env.types.contains_key(&name.text) || env.value_types.contains_key(&name.text) {
                    return Err(Diagnostic::new(
                        name.offset,
                        "pattern binding cannot shadow a generic parameter",
                    ));
                }
                locals
                    .scopes
                    .last_mut()
                    .expect("active pattern scope")
                    .insert(name.text.clone(), None);
            }
            if let Some(guard) = &mut arm.guard {
                self.expression(file, guard, env, locals)?;
            }
            self.statements(file, &mut arm.body, env, locals)?;
            if let Some(tail) = &mut arm.tail {
                self.expression(file, tail, env, locals)?;
            }
            Ok(())
        })
    }

    fn expression_block(
        &mut self,
        file: usize,
        block: &mut syntax::Block,
        env: &Environment,
        locals: &mut Locals,
    ) -> Result<()> {
        with_scope(locals, |locals| {
            self.statements(file, &mut block.statements, env, locals)?;
            if let Some(tail) = &mut block.tail {
                self.expression(file, tail, env, locals)?;
            }
            Ok(())
        })
    }

    fn expression(
        &mut self,
        file: usize,
        value: &mut Expression,
        env: &Environment,
        locals: &mut Locals,
    ) -> Result<()> {
        if !self.abstract_mode
            && matches!(value.kind, E::Call(..) | E::Binary(..))
            && let Some(binding) = self.bindings.get(&(file, value.token.offset)).cloned()
        {
            let (owner, target) = env.methods.get(&binding.method).ok_or_else(|| {
                Diagnostic::new(value.token.offset, "missing selected interface operation")
            })?;
            if let Some(op) = binding.operator {
                let E::Binary(left, right) = &mut value.kind else {
                    return Err(Diagnostic::new(
                        value.token.offset,
                        "invalid comparison operator binding",
                    ));
                };
                let mut left = left.as_ref().clone();
                let mut right = right.as_ref().clone();
                self.expression(file, &mut left, env, locals)?;
                self.expression(file, &mut right, env, locals)?;
                let target = self.qualify(file, *owner, target, &value.token);
                value.kind = E::BoundCompare {
                    op,
                    target: renamed(&value.token, target),
                    left: Box::new(left),
                    right: Box::new(right),
                };
                return Ok(());
            }
            let mut arguments = match &value.kind {
                E::Binary(left, right) if !binding.receiver => {
                    vec![left.as_ref().clone(), right.as_ref().clone()]
                }
                E::Call(callee, arguments) if binding.receiver => {
                    let receiver = match &callee.kind {
                        E::Field(receiver, _) => receiver.as_ref().clone(),
                        E::Name => Expression {
                            token: renamed(
                                &callee.token,
                                callee.token.text.rsplit_once('.').unwrap().0.into(),
                            ),
                            kind: E::Name,
                        },
                        _ => {
                            return Err(Diagnostic::new(
                                value.token.offset,
                                "invalid receiver binding",
                            ));
                        }
                    };
                    let mut arguments = arguments.clone();
                    arguments.insert(0, receiver);
                    arguments
                }
                _ => {
                    return Err(Diagnostic::new(
                        value.token.offset,
                        "invalid interface operation binding",
                    ));
                }
            };
            let target = self.qualify(file, *owner, target, &value.token);
            value.kind = E::Call(
                Box::new(Expression {
                    token: renamed(&value.token, target),
                    kind: E::Name,
                }),
                std::mem::take(&mut arguments),
            );
        }
        match &mut value.kind {
            E::Call(callee, arguments) => {
                if env.ambiguous.contains(&callee.token.text) {
                    return Err(Diagnostic::new(
                        callee.token.offset,
                        "ambiguous interface method; qualify it as Type.Interface.method",
                    ));
                }
                if let E::Specialize(target, parameters) = &callee.kind {
                    if !matches!(target.kind, E::Name) {
                        return Err(Diagnostic::new(
                            target.token.offset,
                            "generic call requires a function name",
                        ));
                    }
                    let has_template = self.templates.iter().any(|(owner, function)| {
                        visible(
                            &self.project,
                            file,
                            *owner,
                            &function.name,
                            function.visibility,
                            &target.token.text,
                        )
                    });
                    let name = if let Some(name) =
                        self.qualified_method(file, &target.token, parameters, env)?
                    {
                        name
                    } else if !has_template
                        && matches!(
                            crate::aggregate::lookup_declaration(
                                &self.project,
                                file,
                                &target.token
                            )
                            .0
                            .as_slice(),
                            [(_, crate::aggregate::Declaration::Record(_))]
                        )
                    {
                        let mut type_args = Vec::with_capacity(parameters.len());
                        for param in parameters {
                            match param {
                                A::Type(ty) => type_args.push(ty.clone()),
                                A::Value(expr) if matches!(expr.kind, E::Name | E::Literal) => {
                                    type_args.push(TypeExpr {
                                        token: expr.token.clone(),
                                        kind: TypeKind::Name,
                                    });
                                }
                                A::Value(expr) => {
                                    return Err(Diagnostic::new(
                                        expr.token.offset,
                                        "generic type argument requires a constant or type",
                                    ));
                                }
                            }
                        }
                        let mut ty_expr = TypeExpr {
                            token: target.token.clone(),
                            kind: TypeKind::Applied(type_args),
                        };
                        self.rewrite_ty(file, &mut ty_expr, env)?;
                        let mut args = std::mem::take(arguments);
                        for arg in &mut args {
                            self.expression(file, arg, env, locals)?;
                        }
                        value.token.offset = target.token.offset;
                        value.kind = E::TupleRecord(ty_expr, args);
                        return Ok(());
                    } else if locals.defer_unknown_calls && !has_template {
                        // Only a concrete specialization can select this branch.
                        return Ok(());
                    } else {
                        self.specialize(file, &target.token, parameters, env)?
                    };
                    callee.token = renamed(&target.token, name);
                    callee.kind = E::Name;
                } else if let E::Field(base, method_name) = &callee.kind
                    && let E::Specialize(target, parameters) = &base.kind
                    && matches!(target.kind, E::Name)
                    && let [(_, decl)] =
                        crate::aggregate::lookup_declaration(&self.project, file, &target.token)
                            .0
                            .as_slice()
                {
                    let is_enum_variant = match decl {
                        crate::aggregate::Declaration::Enumeration(enumeration) => enumeration
                            .variants
                            .iter()
                            .any(|(variant, _)| variant.text == method_name.text),
                        crate::aggregate::Declaration::Record(_) => false,
                    };
                    if !is_enum_variant {
                        let type_args = parameters
                            .iter()
                            .map(|arg| match arg {
                                A::Type(ty) => ty.clone(),
                                A::Value(expr) => TypeExpr {
                                    token: expr.token.clone(),
                                    kind: TypeKind::Name,
                                },
                            })
                            .collect();
                        let mut ty_expr = TypeExpr {
                            token: target.token.clone(),
                            kind: TypeKind::Applied(type_args),
                        };
                        self.rewrite_ty(file, &mut ty_expr, env)?;
                        let ty = self.types.resolve(&self.project, file, &ty_expr)?;
                        let (owner, name) = self
                            .find_inherent_method(file, ty, &method_name.text)
                            .ok_or_else(|| {
                                Diagnostic::new(
                                    method_name.offset,
                                    format!(
                                        "no visible inherent method '{}' for type",
                                        method_name.text
                                    ),
                                )
                            })?;
                        callee.token =
                            renamed(method_name, self.qualify(file, owner, &name, method_name));
                        callee.kind = E::Name;
                    }
                } else if let Some((owner, name)) = env.methods.get(&callee.token.text) {
                    callee.token.text = self.qualify(file, *owner, name, &callee.token);
                } else if callee
                    .token
                    .text
                    .split_once('.')
                    .is_some_and(|(name, _)| env.types.contains_key(name))
                {
                    return Err(Diagnostic::new(
                        callee.token.offset,
                        "operation is not declared by the generic parameter's interface constraints",
                    ));
                }
                self.expression(file, callee, env, locals)?;
                let intrinsic = matches!(callee.kind, E::Name).then(|| {
                    crate::intrinsics::qualified(
                        &callee.token.text,
                        &self.project.sources[file].imports,
                    )
                });
                let type_arg_zero = matches!(
                    intrinsic.as_deref(),
                    Some(
                        "mem.raw_to_callback"
                            | "mem.size_of"
                            | "mem.align_of"
                            | "mem.raw_ptr_from_addr"
                            | "mem.raw_ptr_null"
                            | "mem.raw_ptr_cast"
                            | "mem.raw_ptr_from_raw"
                    )
                ) || (intrinsic.as_deref() == Some("storage.heap")
                    && arguments.len() == 3);
                for (index, argument) in arguments.iter_mut().enumerate() {
                    if index == 0 && type_arg_zero {
                        match &mut argument.kind {
                            E::Type(ty_expr) => self.rewrite_ty(file, ty_expr, env)?,
                            E::Name => {
                                let mut ty_expr = TypeExpr {
                                    token: argument.token.clone(),
                                    kind: TypeKind::Name,
                                };
                                self.rewrite_ty(file, &mut ty_expr, env)?;
                                argument.kind = E::Type(ty_expr);
                            }
                            E::Specialize(base, params) if matches!(base.kind, E::Name) => {
                                let mut type_args = Vec::with_capacity(params.len());
                                let mut convertible = true;
                                for param in params.iter() {
                                    match param {
                                        A::Type(ty) => type_args.push(ty.clone()),
                                        A::Value(expr)
                                            if matches!(expr.kind, E::Name | E::Literal) =>
                                        {
                                            type_args.push(TypeExpr {
                                                token: expr.token.clone(),
                                                kind: TypeKind::Name,
                                            });
                                        }
                                        A::Value(_) => {
                                            convertible = false;
                                            break;
                                        }
                                    }
                                }
                                if convertible {
                                    let mut ty_expr = TypeExpr {
                                        token: base.token.clone(),
                                        kind: TypeKind::Applied(type_args),
                                    };
                                    self.rewrite_ty(file, &mut ty_expr, env)?;
                                    argument.kind = E::Type(ty_expr);
                                } else {
                                    self.expression(file, argument, env, locals)?;
                                }
                            }
                            _ => self.expression(file, argument, env, locals)?,
                        }
                    } else {
                        self.expression(file, argument, env, locals)?;
                    }
                }
            }
            E::Specialize(..) => {
                return Err(Diagnostic::new(
                    value.token.offset,
                    "generic specialization requires a direct function call",
                ));
            }
            E::Record(name, fields) => {
                if env.types.contains_key(&name.token.text) {
                    return Err(Diagnostic::new(
                        name.token.offset,
                        "ordinary generics cannot construct unknown fields",
                    ));
                }
                self.rewrite_ty(file, name, env)?;
                for (_, field) in fields {
                    self.expression(file, field, env, locals)?;
                }
            }
            E::TupleRecord(name, args) => {
                if env.types.contains_key(&name.token.text) {
                    return Err(Diagnostic::new(
                        name.token.offset,
                        "ordinary generics cannot construct unknown fields",
                    ));
                }
                self.rewrite_ty(file, name, env)?;
                for arg in args {
                    self.expression(file, arg, env, locals)?;
                }
            }
            E::Not(inner)
            | E::Unary(inner)
            | E::Deref(inner)
            | E::Try(inner)
            | E::Await(inner)
            | E::Move(inner)
            | E::Borrow { inner, .. }
            | E::Repeat(inner, _)
            | E::Field(inner, _) => self.expression(file, inner, env, locals)?,
            E::Binary(left, right)
            | E::BoundCompare { left, right, .. }
            | E::Assign(left, right)
            | E::CompoundAssign(left, right)
            | E::Index(left, right) => {
                self.expression(file, left, env, locals)?;
                self.expression(file, right, env, locals)?;
            }
            E::Tuple(values) | E::Array(values) => {
                for value in values {
                    self.expression(file, value, env, locals)?;
                }
            }
            E::Name => {
                if let Some(constant) = env.constants.get(&value.token.text) {
                    let (owner, name) = &constant.target;
                    let name = self.qualify(file, *owner, name, &value.token);
                    value.kind = E::Call(
                        Box::new(Expression {
                            token: renamed(&value.token, name),
                            kind: E::Name,
                        }),
                        Vec::new(),
                    );
                }
            }
            E::If {
                comptime,
                condition,
                yes,
                no,
            } => {
                let taken = if *comptime {
                    self.try_eval_rewrite_comptime_bool(file, condition, env, locals)?
                } else {
                    None
                };
                if let Some(taken) = taken {
                    let (chosen, skipped) = if taken { (yes, no) } else { (no, yes) };
                    self.expression_block(file, chosen, env, locals)?;
                    if chosen.statements.is_empty()
                        && let Some(tail) = chosen.tail.take()
                    {
                        *value = *tail;
                        return Ok(());
                    }
                    *condition = Box::new(Expression {
                        token: renamed(&condition.token, taken.to_string()),
                        kind: E::Literal,
                    });
                    skipped.statements.clear();
                    skipped.tail = None;
                } else {
                    self.expression(file, condition, env, locals)?;
                    locals.with_deferred_calls(self.abstract_mode && *comptime, |locals| {
                        self.expression_block(file, yes, env, locals)?;
                        self.expression_block(file, no, env, locals)
                    })?;
                }
            }
            E::Match { value, arms } => {
                self.expression(file, value, env, locals)?;
                for arm in arms {
                    self.match_arm(file, arm, env, locals)?;
                }
            }
            E::Type(ty) => self.rewrite_ty(file, ty, env)?,
            E::Literal | E::Void => {}
        }
        Ok(())
    }
}

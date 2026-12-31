use super::{
    A, BoundRequirement, Diagnostic, E, Environment, Expansion, Expression, P, Result, S, Token,
    Type, TypeExpr, TypeKind, Visibility, renamed, visible,
};

impl Expansion {
    pub(super) fn specialize(
        &mut self,
        file: usize,
        callee: &Token,
        arguments: &[A],
        parent: &Environment,
    ) -> Result<String> {
        let candidates: Vec<_> = self
            .templates
            .iter()
            .enumerate()
            .filter(|(_, (owner, f))| {
                visible(
                    &self.project,
                    file,
                    *owner,
                    &f.name,
                    f.visibility,
                    &callee.text,
                )
            })
            .map(|(id, _)| id)
            .collect();
        if candidates.len() != 1 {
            return Err(Diagnostic::new(
                callee.offset,
                "generic call requires one visible generic function",
            ));
        }
        let id = candidates[0];
        let (owner, mut function) = self.templates[id].clone();
        if arguments.len() != function.generics.len() {
            return Err(Diagnostic::new(
                callee.offset,
                "generic argument count does not match parameters",
            ));
        }
        let mut env = Environment::default();
        let mut identity = crate::identity::GenericSpecializationIdentity::new(
            &self.project.sources[owner].logical,
            &function.name.text,
        );
        for (parameter, argument) in function.generics.iter().zip(arguments) {
            match (parameter, argument) {
                (P::Type(name, bounds), A::Type(expression)) => {
                    let mut expression = expression.clone();
                    self.rewrite_ty(file, &mut expression, parent)?;
                    let ty = self.types.resolve(&self.project, file, &expression)?;
                    if ty == Type::Void || self.types.contains_result(ty) {
                        return Err(Diagnostic::new(
                            expression.token.offset,
                            "generic type arguments currently require values without pending Results",
                        ));
                    }
                    let target_expr = expression.clone();
                    identity.push_type(&format!("{ty:?}"));
                    expression.kind = TypeKind::Resolved(ty);
                    env.types.insert(name.text.clone(), expression);
                    if self.project.symbols.is_some() {
                        env.type_origins
                            .insert(name.text.clone(), (owner, name.clone()));
                    }
                    for bound in bounds {
                        self.check_bound_requirement(
                            &BoundRequirement {
                                owner,
                                ty,
                                target_expr: Some(&target_expr),
                                param_name: name,
                                bound,
                                offset: callee.offset,
                            },
                            parent,
                            &mut env,
                        )?;
                    }
                }
                (P::Value(name, ty), A::Value(value)) => {
                    let value = if matches!(value.kind, E::Name) {
                        parent.values.get(&value.token.text).unwrap_or(value)
                    } else {
                        value
                    };
                    if self.abstract_mode && matches!(value.kind, E::Name) {
                        let actual = parent.value_types.get(&value.token.text).ok_or_else(|| {
                            Diagnostic::new(
                                value.token.offset,
                                "comptime argument must be a declared comptime parameter or literal",
                            )
                        })?;
                        if Type::parse(&actual.token, self.project.settings.pointer_bits)?
                            != Type::parse(&ty.token, self.project.settings.pointer_bits)?
                        {
                            return Err(Diagnostic::new(
                                value.token.offset,
                                "comptime argument type does not match parameter",
                            ));
                        }
                        env.value_types.insert(name.text.clone(), ty.clone());
                        continue;
                    }
                    let value = literal(value, ty, self.project.settings.pointer_bits)?;
                    identity.push_value(&ty.token.text, &value.token.text);
                    env.values.insert(name.text.clone(), value);
                    env.value_types.insert(name.text.clone(), ty.clone());
                }
                _ => {
                    return Err(Diagnostic::new(
                        callee.offset,
                        "generic argument kind does not match type/comptime parameter",
                    ));
                }
            }
        }
        let identity_key = identity.key();
        if let Some((owner, name)) = self.specializations.get(&identity_key).cloned() {
            return Ok(self.qualify(file, owner, &name, callee));
        }
        if parent.specialization_depth >= 256 {
            return Err(Diagnostic::new(
                callee.offset,
                "generic specialization depth exceeded (256)",
            ));
        }
        env.specialization_depth = parent.specialization_depth + 1;
        if self.specializations.len() >= 4096 {
            return Err(Diagnostic::new(
                callee.offset,
                "generic specialization limit exceeded (4096)",
            ));
        }
        let name = identity.symbol();
        self.specializations
            .insert(identity_key, (owner, name.clone()));
        function.name.text.clone_from(&name);
        function.visibility = Visibility::Public;
        function.generics.clear();
        function.signature_only = self.abstract_mode;
        if self.abstract_mode {
            function.body.clear();
        }
        self.rewrite_function(owner, &mut function, &env)?;
        if !self.abstract_mode {
            for (name, value) in &env.values {
                function.body.insert(
                    0,
                    S::Local {
                        name: renamed(&value.token, name.clone()),
                        mutable: false,
                        ty: Some(env.value_types[name].clone()),
                        value: Some(value.clone()),
                    },
                );
            }
        }
        self.project.sources[owner].unit.functions.push(function);
        Ok(self.qualify(file, owner, &name, callee))
    }
}

pub(super) fn literal(value: &Expression, ty: &TypeExpr, pointer_bits: u8) -> Result<Expression> {
    let invalid = || {
        Diagnostic::new(
            value.token.offset,
            "comptime argument must be a literal matching its parameter type",
        )
    };
    if !matches!(value.kind, E::Literal) {
        return Err(invalid());
    }
    let mut value = value.clone();
    match Type::parse(&ty.token, pointer_bits)? {
        Type::Bool if matches!(value.token.text.as_str(), "true" | "false") => {}
        Type::Integer(integer) => {
            use crate::arithmetic::{
                convert::{Mode, Number},
                number_literal,
            };
            let (checked, error) =
                number_literal::convert(&value.token.text, Number::Integer(integer), Mode::Exact)
                    .map_err(|_| invalid())?;
            if error {
                return Err(invalid());
            }
            if let crate::check::ExpressionKind::Integer(text) = checked.kind {
                value.token.text = text;
            }
        }
        _ => return Err(invalid()),
    }
    Ok(value)
}

use super::{Diagnostic, E, Expression, Reflection, Result, Shape, Token, Type, syntax};

enum Builder<'a> {
    Sum(&'a Expression),
    Project(&'a Expression, &'a Token),
    Borrow(&'a Expression, &'a Token),
}

impl<'a> Builder<'a> {
    fn parse(expression: &'a Expression) -> Result<Self> {
        if let E::Call(callee, args) = &expression.kind {
            match (callee.token.text.as_str(), args.as_slice()) {
                ("reflect.sum", [schema]) => return Ok(Self::Sum(schema)),
                ("reflect.project", [schema, field]) if matches!(field.kind, E::Name) => {
                    return Ok(Self::Project(schema, &field.token));
                }
                ("reflect.borrow", [schema, field]) if matches!(field.kind, E::Name) => {
                    return Ok(Self::Borrow(schema, &field.token));
                }
                _ => {}
            }
        }
        Err(Diagnostic::new(
            expression.token.offset,
            "expected reflect.sum(schema), reflect.project(schema, field), or reflect.borrow(schema, field)",
        ))
    }

    fn schema(&self) -> &Expression {
        match self {
            Self::Sum(schema) | Self::Project(schema, _) | Self::Borrow(schema, _) => schema,
        }
    }
}

impl Reflection {
    pub(super) fn function(&mut self, file: usize, function: &mut syntax::Function) -> Result<()> {
        let generator = function.generator.as_ref().unwrap();
        self.charge(1, &generator.token)?;
        if !function.generics.is_empty() || function.parameters.len() != 1 {
            return Err(Diagnostic::new(
                function.name.offset,
                "generated function requires one concrete record parameter",
            ));
        }
        let builder = Builder::parse(generator)?;
        let schema = self.fields(file, builder.schema())?;
        if schema.fields.len() > 128 {
            return Err(Diagnostic::new(
                generator.token.offset,
                "function builder supports at most 128 fields",
            ));
        }
        self.charge(schema.fields.len() as u64, &generator.token)?;
        let (parameter, annotation) = &function.parameters[0];
        self.dependencies(file, annotation)?;
        let mut ty = self.types.resolve(&self.project, file, annotation)?;
        let mut receiver = Expression {
            token: parameter.clone(),
            kind: E::Name,
        };
        if let Type::Aggregate(key) = ty
            && let Shape::Reference { inner, .. } = self.types.get(key)
        {
            ty = *inner;
            receiver = Expression {
                token: parameter.clone(),
                kind: E::Deref(Box::new(receiver)),
            };
        }
        let mut fields = Vec::new();
        for (name, expected, _) in schema.fields {
            let token = Token {
                text: name.text,
                ..generator.token.clone()
            };
            let (_, actual) = self.types.field(&self.project, file, ty, &token)?;
            let expected = self.types.resolve(&self.project, file, &expected)?;
            if actual != expected {
                return Err(Diagnostic::new(
                    token.offset,
                    "function parameter field type does not match its schema",
                ));
            }
            if matches!(builder, Builder::Sum(_))
                && !matches!(actual, Type::Integer(_) | Type::Float(_))
            {
                return Err(Diagnostic::new(
                    token.offset,
                    "sum builder requires numeric fields",
                ));
            }
            fields.push((
                token.clone(),
                Expression {
                    token: token.clone(),
                    kind: E::Field(Box::new(receiver.clone()), token),
                },
            ));
        }
        let mut body = Vec::new();
        let result = match builder {
            Builder::Sum(_) => {
                if fields.is_empty() {
                    return Err(Diagnostic::new(
                        generator.token.offset,
                        "sum builder requires at least one field",
                    ));
                }
                let mut previous = None;
                for (index, (_, field)) in fields.into_iter().enumerate() {
                    let value = if let Some(previous) = previous {
                        Expression {
                            token: Token {
                                text: "+".into(),
                                ..generator.token.clone()
                            },
                            kind: E::Binary(Box::new(previous), Box::new(field)),
                        }
                    } else {
                        field
                    };
                    let name = Token {
                        text: format!("$sum_{index}"),
                        ..generator.token.clone()
                    };
                    body.push(syntax::Statement::Local {
                        name: name.clone(),
                        mutable: false,
                        ty: None,
                        value: Some(value),
                    });
                    previous = Some(Expression {
                        token: name,
                        kind: E::Name,
                    });
                }
                previous.unwrap()
            }
            Builder::Project(_, selected) | Builder::Borrow(_, selected) => {
                let result = fields
                    .into_iter()
                    .find(|(name, _)| name.text == selected.text)
                    .map(|(_, value)| value)
                    .ok_or_else(|| Diagnostic::new(selected.offset, "unknown schema field"))?;
                if matches!(builder, Builder::Borrow(..)) {
                    Expression {
                        token: generator.token.clone(),
                        kind: E::Borrow {
                            inner: Box::new(result),
                            mutable: false,
                        },
                    }
                } else {
                    result
                }
            }
        };
        body.push(syntax::Statement::Return(
            function.name.clone(),
            Some(result),
        ));
        function.body = body;
        Ok(())
    }
}

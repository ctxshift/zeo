use super::{Checker, Diagnostic, Expression, ExpressionKind, Result, Token, syntax};

impl Checker<'_> {
    pub(super) fn make_closure(
        &mut self,
        name: &Token,
        captures: &[syntax::Expression],
    ) -> Result<Expression> {
        let root = Token {
            text: name.text.split('.').next().unwrap().into(),
            ..name.clone()
        };
        if self.lookup(&root).is_some() {
            return Err(Diagnostic::new(
                name.offset,
                "closure body must be an unshadowed function name",
            ));
        }
        let ty = self
            .types
            .closure_type(self.project, self.file, name, captures.len())?;
        let parameters = self.types.closure(ty).unwrap().captures.clone();
        let mut values = Vec::new();
        for (capture, parameter) in captures.iter().zip(parameters) {
            let value = self.expression_with(capture, Some(parameter))?;
            self.require(value.ty, parameter, capture.span())?;
            values.push(value);
        }
        let loans = values
            .iter()
            .filter_map(|v| self.reference_origin(v))
            .collect();
        let value = Expression {
            ty,
            kind: ExpressionKind::Closure(values),
        };
        if self.types.carries_borrow(ty) {
            let loan = self.combine_loans(loans, self.types.exclusive_reference(ty));
            Ok(self.attach_loan(value, loan))
        } else {
            Ok(value)
        }
    }

    pub(super) fn call_closure(
        &mut self,
        arguments: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        let Some((environment, arguments)) = arguments.split_first() else {
            return Err(Diagnostic::new(
                token.offset,
                "closure.call requires a closure value",
            ));
        };
        let environment = self.expression(environment)?;
        let closure = self.types.closure(environment.ty).cloned().ok_or_else(|| {
            Diagnostic::new(
                token.offset,
                "closure.call requires a concrete closure value",
            )
        })?;
        if arguments.len() != closure.parameters.len() {
            return Err(Diagnostic::new(
                token.offset,
                "wrong closure argument count",
            ));
        }
        let function = self
            .project
            .sources
            .iter()
            .flat_map(|source| {
                source
                    .unit
                    .functions
                    .iter()
                    .map(move |function| (source, function))
            })
            .enumerate()
            .find(|(_, (source, function))| {
                format!("{}::{}", source.logical, function.name.text) == closure.function
            })
            .map(|(id, _)| id)
            .ok_or_else(|| Diagnostic::new(token.offset, "closure body is unavailable"))?;
        let mut values = Vec::new();
        for (argument, parameter) in arguments.iter().zip(&closure.parameters) {
            let value = self.call_argument(argument, *parameter)?;
            self.require(value.ty, *parameter, argument.span())?;
            values.push(value);
        }
        Ok(Expression {
            ty: closure.result,
            kind: ExpressionKind::ClosureCall {
                function,
                environment: Box::new(environment),
                arguments: values,
            },
        })
    }
}

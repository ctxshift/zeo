use super::{Checker, Diagnostic, E, Expression, ExpressionKind, Result, Token, syntax};

impl Checker<'_> {
    pub(super) fn packed_projection(&self, expression: &Expression) -> bool {
        match &expression.kind {
            ExpressionKind::Field(base, _) => {
                self.types.representation(base.ty).is_some_and(|r| r.packed)
                    || self.packed_projection(base)
            }
            ExpressionKind::Index(base, _, _) | ExpressionKind::Reference(base, _) => {
                self.packed_projection(base)
            }
            _ => false,
        }
    }
    pub(super) fn callback_null(
        &mut self,
        arguments: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        let [argument] = arguments else {
            return Err(Diagnostic::new(
                token.offset,
                "ffi.callback_null expects one Callback<A..., R> type argument",
            ));
        };
        Ok(Expression {
            source_offset: None,
            ty: self.callback_type_arg(argument, token, "ffi.callback_null")?,
            kind: ExpressionKind::PointerSentinel(0),
        })
    }

    pub(super) fn callback(
        &mut self,
        arguments: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        let [argument] = arguments else {
            return Err(Diagnostic::new(
                token.offset,
                "ffi.callback expects one exported C function name",
            ));
        };
        let root = Token {
            text: argument.token.text.split('.').next().unwrap().into(),
            ..argument.token.clone()
        };
        if self.lookup(&root).is_some() {
            return Err(Diagnostic::new(
                argument.token.offset,
                "ffi.callback requires an unshadowed export C function name",
            ));
        }
        let signature = self
            .signatures
            .get(&argument.token.text)
            .filter(|_| matches!(argument.kind, E::Name))
            .filter(|s| s.boundary == Some(syntax::Boundary::Export))
            .ok_or_else(|| {
                Diagnostic::new(
                    argument.token.offset,
                    "ffi.callback requires an export C function",
                )
            })?;
        Ok(Expression {
            source_offset: None,
            ty: self
                .types
                .callback(signature.parameters.clone(), signature.result, token)?,
            kind: ExpressionKind::FunctionPointer(signature.id),
        })
    }
}

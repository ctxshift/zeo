use super::*;
impl Checker<'_> {
    pub(super) fn permission(
        &mut self,
        name: &str,
        args: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        if !matches!(name, "require_send" | "require_sync") || args.len() != 1 {
            return Err(Diagnostic::new(
                token.offset,
                "thread permission query expects one reference",
            ));
        }
        let value = self.expression(&args[0])?;
        let Some((ty, _)) = self.types.reference_parts(value.ty) else {
            return Err(Diagnostic::new(
                token.offset,
                "thread permission query expects a reference",
            ));
        };
        Ok(Expression {
            ty: Type::Void,
            kind: ExpressionKind::Permission {
                shared: name == "require_sync",
                ty,
                offset: token.offset,
                value: Box::new(value),
            },
        })
    }
}

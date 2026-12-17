use super::{Checker, Diagnostic, Expression, ExpressionKind, Result, Token, Type, syntax};
impl Checker<'_> {
    pub(super) fn permission(
        &mut self,
        name: &str,
        args: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        if name == "send_raw" {
            if args.len() != 1 {
                return Err(Diagnostic::new(
                    token.offset,
                    "intrinsic.thread.send_raw expects one RawPointer argument",
                ));
            }
            if self.unsafe_depth == 0 {
                return Err(Diagnostic::new(
                    token.offset,
                    "intrinsic.thread.send_raw requires an unsafe block and a thread-safety contract",
                ));
            }
            let value = self.expression(&args[0])?;
            if self.types.memory_kind(value.ty) != Some(crate::memory::Kind::RawPointer) {
                return Err(Diagnostic::new(
                    token.offset,
                    "intrinsic.thread.send_raw requires a RawPointer",
                ));
            }
            return Ok(Expression {
                source_offset: None,
                ty: self.types.memory(crate::memory::Kind::SendRawPtr),
                kind: ExpressionKind::Memory(crate::memory::Operation::SendRaw, vec![value]),
            });
        }
        if name == "raw_ptr" {
            if args.len() != 1 {
                return Err(Diagnostic::new(
                    token.offset,
                    "intrinsic.thread.raw_ptr expects one SendRawPtr argument",
                ));
            }
            let value = self.expression(&args[0])?;
            if self.types.memory_kind(value.ty) != Some(crate::memory::Kind::SendRawPtr) {
                return Err(Diagnostic::new(
                    token.offset,
                    "intrinsic.thread.raw_ptr requires a SendRawPtr",
                ));
            }
            return Ok(Expression {
                source_offset: None,
                ty: self.types.memory(crate::memory::Kind::RawPointer),
                kind: ExpressionKind::Memory(crate::memory::Operation::UnwrapRaw, vec![value]),
            });
        }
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
            source_offset: None,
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

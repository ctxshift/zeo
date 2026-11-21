use super::{Checker, Diagnostic, Expression, ExpressionKind, Result, Token, Type, syntax};
use crate::fmt::Operation as Op;

impl Checker<'_> {
    fn fmt_primitive(&self, name: &str, token: &Token) -> Result<Type> {
        Type::parse(
            &Token {
                text: name.into(),
                ..token.clone()
            },
            self.project.settings.pointer_bits,
        )
    }

    pub(super) fn fmt_operation(
        &mut self,
        name: &str,
        args: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        let (op, arity) = match name {
            "format_i64" => (Op::FormatI64, 2),
            "format_u64" => (Op::FormatU64, 2),
            "format_usize" => (Op::FormatUsize, 2),
            "format_hex_u64" => (Op::FormatHexU64, 2),
            "format_f64" => (Op::FormatF64, 3),
            "format_bool" => (Op::FormatBool, 2),
            "write_text" => (Op::WriteText, 3),
            "parse_i64_slice" => (Op::ParseI64Slice, 1),
            _ => {
                return Err(Diagnostic::new(
                    token.offset,
                    format!("unknown intrinsic.fmt operation '{name}'"),
                ));
            }
        };
        if args.len() != arity {
            return Err(Diagnostic::new(
                token.offset,
                format!("wrong intrinsic.fmt.{name} argument count"),
            ));
        }

        let usize_ty = self.fmt_primitive("usize", token)?;
        let opt_usize_ty = self.types.optional(usize_ty, token)?;
        let slice_mut_ty = self.types.memory(crate::memory::Kind::SliceMut);

        let checked_args = match op {
            Op::FormatI64 => {
                let i64_ty = self.fmt_primitive("i64", token)?;
                let value = self.expression_with(&args[0], Some(i64_ty))?;
                self.require(value.ty, i64_ty, args[0].span())?;
                let buf = self.expression_with(&args[1], Some(slice_mut_ty))?;
                self.require(buf.ty, slice_mut_ty, args[1].span())?;
                vec![value, buf]
            }
            Op::FormatU64 | Op::FormatHexU64 => {
                let u64_ty = self.fmt_primitive("u64", token)?;
                let value = self.expression_with(&args[0], Some(u64_ty))?;
                self.require(value.ty, u64_ty, args[0].span())?;
                let buf = self.expression_with(&args[1], Some(slice_mut_ty))?;
                self.require(buf.ty, slice_mut_ty, args[1].span())?;
                vec![value, buf]
            }
            Op::FormatUsize => {
                let value = self.expression_with(&args[0], Some(usize_ty))?;
                self.require(value.ty, usize_ty, args[0].span())?;
                let buf = self.expression_with(&args[1], Some(slice_mut_ty))?;
                self.require(buf.ty, slice_mut_ty, args[1].span())?;
                vec![value, buf]
            }
            Op::FormatF64 => {
                let f64_ty = self.fmt_primitive("f64", token)?;
                let u8_ty = self.fmt_primitive("u8", token)?;
                let value = self.expression_with(&args[0], Some(f64_ty))?;
                self.require(value.ty, f64_ty, args[0].span())?;
                let decimals = self.expression_with(&args[1], Some(u8_ty))?;
                self.require(decimals.ty, u8_ty, args[1].span())?;
                let buf = self.expression_with(&args[2], Some(slice_mut_ty))?;
                self.require(buf.ty, slice_mut_ty, args[2].span())?;
                vec![value, decimals, buf]
            }
            Op::FormatBool => {
                let bool_ty = self.fmt_primitive("bool", token)?;
                let value = self.expression_with(&args[0], Some(bool_ty))?;
                self.require(value.ty, bool_ty, args[0].span())?;
                let buf = self.expression_with(&args[1], Some(slice_mut_ty))?;
                self.require(buf.ty, slice_mut_ty, args[1].span())?;
                vec![value, buf]
            }
            Op::WriteText => {
                let text_ty = self.types.memory(crate::memory::Kind::Text);
                let dst = self.expression_with(&args[0], Some(slice_mut_ty))?;
                self.require(dst.ty, slice_mut_ty, args[0].span())?;
                let offset = self.expression_with(&args[1], Some(usize_ty))?;
                self.require(offset.ty, usize_ty, args[1].span())?;
                let text = self.expression_with(&args[2], Some(text_ty))?;
                self.require(text.ty, text_ty, args[2].span())?;
                vec![dst, offset, text]
            }
            Op::ParseI64Slice => {
                let slice_ty = self.types.memory(crate::memory::Kind::Slice);
                let s = self.expression_with(&args[0], Some(slice_ty))?;
                self.require(s.ty, slice_ty, args[0].span())?;
                vec![s]
            }
        };

        let return_ty = if matches!(op, Op::ParseI64Slice) {
            let i64_ty = self.fmt_primitive("i64", token)?;
            self.types.optional(i64_ty, token)?
        } else {
            opt_usize_ty
        };

        Ok(Expression {
            ty: return_ty,
            kind: ExpressionKind::Fmt(op, checked_args),
        })
    }
}

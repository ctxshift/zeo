use super::{Emitter, Expression, Type};
use crate::fmt::Operation as Op;

impl Emitter<'_> {
    pub(super) fn fmt_operation(&mut self, op: Op, args: &[Expression], ty: Type) -> String {
        let mut values = Vec::new();
        for arg in args {
            let value = self.expression(arg);
            values.push(self.temporary(arg.ty, &value));
        }
        let result = self.temporary(ty, "{0}");
        if matches!(op, Op::ParseI64Slice) {
            let out_val = self.temporary_c("int64_t", "0");
            self.line(&format!(
                "if (zeo_parse_i64({}, &{out_val})) {{ {result}.tag = 1; {result}.payload.v1.f0 = {out_val}; }} else {{ {result}.tag = 0; }}",
                values[0]
            ));
            return result;
        }
        let out_len = self.temporary_c("uintptr_t", "0");
        let call = match op {
            Op::FormatI64 => format!("zeo_fmt_i64({}, {}, &{out_len})", values[0], values[1]),
            Op::FormatU64 => format!("zeo_fmt_u64({}, {}, &{out_len})", values[0], values[1]),
            Op::FormatUsize => format!("zeo_fmt_usize({}, {}, &{out_len})", values[0], values[1]),
            Op::FormatHexU64 => {
                format!("zeo_fmt_hex_u64({}, {}, &{out_len})", values[0], values[1])
            }
            Op::FormatF64 => format!(
                "zeo_fmt_f64({}, {}, {}, &{out_len})",
                values[0], values[1], values[2]
            ),
            Op::FormatBool => format!("zeo_fmt_bool({}, {}, &{out_len})", values[0], values[1]),
            Op::WriteText => format!(
                "zeo_fmt_write_text({}, {}, {}, &{out_len})",
                values[0], values[1], values[2]
            ),
            Op::ParseI64Slice => unreachable!("handled above"),
        };
        self.line(&format!(
            "if ({call}) {{ {result}.tag = 1; {result}.payload.v1.f0 = {out_len}; }} else {{ {result}.tag = 0; }}"
        ));
        result
    }
}

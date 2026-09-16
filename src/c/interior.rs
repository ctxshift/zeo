use super::*;
use crate::interior::{Kind, Operation as Op};
impl Emitter<'_> {
    pub(super) fn interior_operation(&mut self, op: Op, args: &[Expression], ty: Type) -> String {
        let mut values = Vec::new();
        for arg in args {
            let value = self.expression(arg);
            values.push(self.temporary(arg.ty, &value));
        }
        match op {
            Op::Create(_) => self.temporary(ty, &format!("{{{}}}", values[0])),
            Op::Load(Kind::Atomic) => {
                self.temporary(ty, &format!("zeo_atomic_load({})", values[0]))
            }
            Op::Load(Kind::Cell) => self.temporary(ty, &format!("{}->value", values[0])),
            Op::Store(Kind::Atomic) => {
                self.line(&format!("zeo_atomic_store({}, {});", values[0], values[1]));
                String::new()
            }
            Op::Store(Kind::Cell) => {
                self.line(&format!(
                    "*((int32_t *)&{}->value) = {};",
                    values[0], values[1]
                ));
                String::new()
            }
            Op::WrappingFetchAdd => self.temporary(
                ty,
                &format!(
                    "zeo_atomic_wrapping_fetch_add({}, {} )",
                    values[0], values[1]
                ),
            ),
        }
    }
}

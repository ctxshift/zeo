use super::{Emitter, Expression, Type};
use crate::cancellation::Operation as Op;
impl Emitter<'_> {
    pub(super) fn cancellation_operation(
        &mut self,
        op: Op,
        args: &[Expression],
        ty: Type,
    ) -> String {
        if matches!(op, Op::Source) {
            return self.temporary(ty, "{false}");
        }
        let value = self.expression(&args[0]);
        let value = self.temporary(args[0].ty, &value);
        match op {
            Op::Source => unreachable!(),
            // Sources are physically mutable locals; this audited primitive is the
            // only safe write through a shared source capability. It is local-only.
            Op::Token => self.temporary(ty, &format!("{{(bool *)&{value}->requested, false}}")),
            Op::Request => {
                self.line(&format!("*((bool *)&{value}->requested) = true;"));
                String::new()
            }
            Op::Requested => self.temporary(ty, &format!("*{value}.requested")),
            Op::Shield => self.temporary(ty, &format!("{{{value}.requested, true}}")),
            Op::Check => {
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "{result}.tag = (*{value}.requested && !{value}.shielded) ? 1 : 0;"
                ));
                result
            }
        }
    }
}

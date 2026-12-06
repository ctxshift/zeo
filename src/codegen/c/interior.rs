use super::{Emitter, Expression, Type, c_type};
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
            Op::Load(Kind::Atomic(atomic)) => {
                let order = values
                    .get(1)
                    .map_or_else(|| String::from("4"), |v| format!("(int)({v}).tag"));
                self.temporary(
                    ty,
                    &format!("{}_load({}, {})", atomic.c_prefix(), values[0], order),
                )
            }
            Op::Load(Kind::Cell) => self.temporary(ty, &format!("{}->value", values[0])),
            Op::Store(Kind::Atomic(atomic)) => {
                let order = values
                    .get(2)
                    .map_or_else(|| String::from("4"), |v| format!("(int)({v}).tag"));
                self.line(&format!(
                    "{}_store({}, {}, {});",
                    atomic.c_prefix(),
                    values[0],
                    values[1],
                    order
                ));
                String::new()
            }
            Op::Store(Kind::Cell) => {
                self.line(&format!(
                    "*((int32_t *)&{}->value) = {};",
                    values[0], values[1]
                ));
                String::new()
            }
            Op::WrappingFetchAdd(atomic) => {
                let order = values
                    .get(2)
                    .map_or_else(|| String::from("4"), |v| format!("(int)({v}).tag"));
                self.temporary(
                    ty,
                    &format!(
                        "{}_wrapping_fetch_add({}, {}, {})",
                        atomic.c_prefix(),
                        values[0],
                        values[1],
                        order
                    ),
                )
            }
            Op::CompareExchange { kind, weak } => {
                let result = self.temporary(ty, "{0}");
                let succ = values
                    .get(3)
                    .map_or_else(|| String::from("4"), |v| format!("(int)({v}).tag"));
                let fail = values
                    .get(4)
                    .map_or_else(|| String::from("4"), |v| format!("(int)({v}).tag"));
                let prev_init = if kind == crate::interior::AtomicKind::Bool {
                    "false"
                } else {
                    "0"
                };
                let prev = self.temporary_c(&c_type(kind.value_type(64)), prev_init);
                let weak_c = if weak { "true" } else { "false" };
                self.line(&format!(
                    "if ({}_compare_exchange({}, {}, {}, &{prev}, {weak_c}, {succ}, {fail})) {{ {result}.tag = 0; {result}.payload.v0.f0 = {prev}; }} else {{ {result}.tag = 1; {result}.payload.v1.f0 = {prev}; }}",
                    kind.c_prefix(),
                    values[0],
                    values[1],
                    values[2]
                ));
                result
            }
        }
    }
}

use super::{Emitter, Expression, Type, tasks};
use crate::cpu::Operation as Op;
impl Emitter<'_> {
    pub(super) fn worker_adapter(&mut self, id: usize) {
        let name = &self.program.functions[id].symbol;
        self.line(&format!("static bool {name}_worker_poll(void *frame) {{ return {name}_poll(({name}_frame *)frame); }}"));
    }
    pub(super) fn cpu_operation(&mut self, op: Op, args: &[Expression], ty: Type) -> String {
        if matches!(op, Op::Storage) {
            return self.temporary(ty, "{0}");
        }
        let mut values = Vec::new();
        for arg in args {
            let value = self.expression(arg);
            values.push(self.temporary(arg.ty, &value));
        }
        let first = &values[0];
        match op {
            Op::Storage => unreachable!(),
            Op::Start => {
                let id =
                    tasks::task_id(self.program, self.program.types.task(args[1].ty).unwrap().1);
                self.initialize_frame(&format!("{first}->live"), &values[1], id);
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if (zeo_worker_start(&{first}->worker, &{first}->live, {}_worker_poll)) {{",
                    self.program.functions[id].symbol
                ));
                self.line(&format!("{result}.payload.v0.f0.frame = &{first}->live; {result}.payload.v0.f0.worker = &{first}->worker;"));
                self.line(&format!(
                    "}} else {{ {result}.tag=1; {result}.payload.v1.f0={}; }}",
                    values[1]
                ));
                result
            }
            Op::Run | Op::Join => {
                if matches!(op, Op::Join) {
                    self.worker_resume(first);
                }
                self.line(&format!("zeo_worker_join({first}.worker);"));
                if ty == Type::Void {
                    String::new()
                } else {
                    self.temporary(ty, &format!("{first}.frame->result"))
                }
            }
            Op::Shutdown => {
                self.line(&format!("zeo_worker_shutdown(&{first}->worker);"));
                String::new()
            }
        }
    }
}

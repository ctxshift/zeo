use crate::check::{Expression, ExpressionKind as E, Function, Program, Statement as S, Type};

pub fn emit(program: &Program) -> String {
    let mut emitter = Emitter {
        output: String::from(
            "#include <stdbool.h>\n#include <stdint.h>\n#include <limits.h>\n_Static_assert(INT_MAX >= INT32_MAX, \"host requires at least 32-bit int\");\n",
        ),
        next: 0,
    };
    for (id, function) in program.functions.iter().enumerate() {
        emitter.line(&format!("{};", signature(id, function)));
    }
    for (id, function) in program.functions.iter().enumerate() {
        emitter.line(&format!("{} {{", signature(id, function)));
        emitter.statements(&function.body);
        emitter.line("}");
    }
    emitter.line(&format!(
        "int main(void) {{ return (int)chalk_f{}(); }}",
        program.main
    ));
    emitter.output
}

fn c_type(ty: Type) -> &'static str {
    match ty {
        Type::Bool => "bool",
        Type::I32 => "int32_t",
        Type::Void => "void",
    }
}

fn signature(id: usize, function: &Function) -> String {
    let parameters = if function.parameters.is_empty() {
        "void".into()
    } else {
        function
            .parameters
            .iter()
            .map(|(id, ty)| format!("{} chalk_v{id}", c_type(*ty)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "static {} chalk_f{id}({parameters})",
        c_type(function.result)
    )
}

struct Emitter {
    output: String,
    next: usize,
}

impl Emitter {
    fn line(&mut self, text: &str) {
        self.output.push_str(text);
        self.output.push('\n');
    }

    fn temporary(&mut self, ty: Type, value: &str) -> String {
        let name = format!("chalk_t{}", self.next);
        self.next += 1;
        self.line(&format!("{} {name} = {value};", c_type(ty)));
        name
    }

    fn statements(&mut self, statements: &[S]) {
        for statement in statements {
            match statement {
                S::Local(id, value) => {
                    let expression = self.expression(value);
                    self.line(&format!("{} chalk_v{id} = {expression};", c_type(value.ty)));
                }
                S::Return(value) => {
                    let expression = value
                        .as_ref()
                        .map(|value| self.expression(value))
                        .unwrap_or_default();
                    self.line(&format!("return {expression};"));
                }
                S::If(condition, yes, no) => {
                    let condition = self.expression(condition);
                    self.line(&format!("if ({condition}) {{"));
                    self.statements(yes);
                    self.line("} else {");
                    self.statements(no);
                    self.line("}");
                }
                S::While(condition, body) => {
                    self.line("for (;;) {");
                    let condition = self.expression(condition);
                    self.line(&format!("if (!({condition})) break;"));
                    self.statements(body);
                    self.line("}");
                }
                S::Break => self.line("break;"),
                S::Continue => self.line("continue;"),
                S::Block(body) => {
                    self.line("{");
                    self.statements(body);
                    self.line("}");
                }
                S::Expression(value) => {
                    let result = self.expression(value);
                    if !result.is_empty() {
                        self.line(&format!("(void)({result});"));
                    }
                }
            }
        }
    }

    fn expression(&mut self, expression: &Expression) -> String {
        match &expression.kind {
            E::Bool(value) => value.to_string(),
            E::Integer(value) => {
                if *value == i32::MIN {
                    "(-INT32_C(2147483647) - INT32_C(1))".into()
                } else if *value < 0 {
                    format!("(-INT32_C({}))", -value)
                } else {
                    format!("INT32_C({value})")
                }
            }
            E::Void => String::new(),
            E::Local(id) => format!("chalk_v{id}"),
            E::Not(inner) => {
                let inner = self.expression(inner);
                format!("(!({inner}))")
            }
            E::Binary(op, left, right) => {
                let left_value = self.expression(left);
                let left_value = self.temporary(left.ty, &left_value);
                if op == "&&" || op == "||" {
                    let condition = if op == "&&" {
                        left_value.clone()
                    } else {
                        format!("!{left_value}")
                    };
                    self.line(&format!("if ({condition}) {{"));
                    let right = self.expression(right);
                    self.line(&format!("{left_value} = {right};"));
                    self.line("}");
                    left_value
                } else {
                    let right = self.expression(right);
                    self.temporary(Type::Bool, &format!("({left_value} {op} {right})"))
                }
            }
            E::Call(id, arguments) => {
                let mut values = Vec::new();
                for argument in arguments {
                    let value = self.expression(argument);
                    values.push(self.temporary(argument.ty, &value));
                }
                let call = format!("chalk_f{id}({})", values.join(", "));
                if expression.ty == Type::Void {
                    self.line(&format!("{call};"));
                    String::new()
                } else {
                    self.temporary(expression.ty, &call)
                }
            }
            E::Assign(id, value) => {
                let value = self.expression(value);
                self.line(&format!("chalk_v{id} = {value};"));
                String::new()
            }
        }
    }
}

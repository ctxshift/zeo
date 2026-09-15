use crate::check::{Expression, ExpressionKind as E, Function, Program, Statement as S, Type};

pub struct Unit {
    pub file: usize,
    pub code: String,
}

pub fn emit(
    program: &Program,
    project: &crate::project::Project,
    runtime_checks: bool,
) -> Vec<Unit> {
    (0..project.sources.len()).map(|file| {
        let mut emitter = Emitter { output: String::from("#include <stdbool.h>\n#include <stdint.h>\n#include <limits.h>\n_Static_assert(INT_MAX >= INT32_MAX, \"host requires at least 32-bit int\");\n"), next: 0, program, mapping: String::new(), runtime_checks };
        let mut needed = std::collections::BTreeSet::new();
        let mut indices = false;
        emitter.output.push_str(&crate::integer::helpers(runtime_checks));
        for (id, function) in program.functions.iter().enumerate().filter(|(_, f)| f.file == file) {
            needed.insert(id);
            collect_statements(&function.body, &mut needed, &mut indices);
        }
        let mut needed: Vec<_> = needed.into_iter().collect();
        needed.sort_by_key(|&id| &program.functions[id].symbol);
        for id in needed {
            let function = &program.functions[id];
            indices |= function.result.is_index() || function.parameters.iter().any(|(_, ty)| ty.is_index());
            emitter.line(&format!("{};", signature(function)));
        }
        if indices {
            emitter.line(&format!("_Static_assert(sizeof(uintptr_t) * CHAR_BIT == {}, \"unsupported C target index width: host bootstrap and C target must agree\");", usize::BITS));
        }
        for function in program.functions.iter().filter(|f| f.file == file) {
            emitter.next = 0;
            let source = &project.sources[file];
            let line = source.text[..function.offset].bytes().filter(|&b| b == b'\n').count() + 1;
            let path = std::path::absolute(&source.path).unwrap_or_else(|_| source.path.clone());
            let path = path.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "\\r");
            emitter.mapping = format!("#line {line} \"{path}\"\n");
            emitter.line(&format!("{} {{", signature(function)));
            emitter.statements(&function.body);
            emitter.line("}");
        }
        if program.functions[program.main].file == file {
            emitter.mapping = "#line 1 \"<chalk-generated>\"\n".into();
            emitter.line(&format!("int main(void) {{ return (int){}(); }}", program.functions[program.main].symbol));
        }
        Unit { file, code: emitter.output }
    }).collect()
}

fn collect_statements(
    statements: &[S],
    calls: &mut std::collections::BTreeSet<usize>,
    indices: &mut bool,
) {
    for statement in statements {
        match statement {
            S::Local(_, value) | S::Expression(value) => collect_expression(value, calls, indices),
            S::Return(Some(value)) => collect_expression(value, calls, indices),
            S::If(value, yes, no) => {
                collect_expression(value, calls, indices);
                collect_statements(yes, calls, indices);
                collect_statements(no, calls, indices);
            }
            S::While(value, body) => {
                collect_expression(value, calls, indices);
                collect_statements(body, calls, indices);
            }
            S::Block(body) => collect_statements(body, calls, indices),
            _ => {}
        }
    }
}
fn collect_expression(
    expression: &Expression,
    calls: &mut std::collections::BTreeSet<usize>,
    indices: &mut bool,
) {
    *indices |= expression.ty.is_index();
    match &expression.kind {
        E::Call(id, args) => {
            calls.insert(*id);
            for arg in args {
                collect_expression(arg, calls, indices);
            }
        }
        E::Numeric(_, args) => {
            for arg in args {
                collect_expression(arg, calls, indices);
            }
        }
        E::Not(value) | E::Unary(_, value) | E::Assign(_, value) => {
            collect_expression(value, calls, indices)
        }
        E::Binary(_, left, right) => {
            collect_expression(left, calls, indices);
            collect_expression(right, calls, indices);
        }
        _ => {}
    }
}

fn c_type(ty: Type) -> String {
    match ty {
        Type::Bool => "bool".into(),
        Type::Integer(integer) => integer.c_type(),
        Type::Checked(integer) => format!("{}_number", integer.runtime()),
        Type::Void => "void".into(),
    }
}

fn signature(function: &Function) -> String {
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
        "{}{} {}({parameters})",
        if function.private { "static " } else { "" },
        c_type(function.result),
        function.symbol
    )
}

struct Emitter<'a> {
    program: &'a Program,
    output: String,
    next: usize,
    mapping: String,
    runtime_checks: bool,
}

impl Emitter<'_> {
    fn line(&mut self, text: &str) {
        self.output.push_str(&self.mapping);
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
                let Type::Integer(integer) = expression.ty else {
                    unreachable!()
                };
                integer.literal(value)
            }
            E::Void => String::new(),
            E::Local(id) => format!("chalk_v{id}"),
            E::Not(inner) => {
                let inner = self.expression(inner);
                format!("(!({inner}))")
            }
            E::Unary(op, inner) => {
                let operand = self.expression(inner);
                let op = if op == "-" { "neg" } else { op };
                self.integer_operation(op, inner.ty, &operand, Type::I32, "0")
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
                    let right_type = right.ty;
                    let right = self.expression(right);
                    let right = self.temporary(right_type, &right);
                    if expression.ty == Type::Bool {
                        let comparison = if let Type::Integer(integer) = left.ty
                            && integer.bits > 64
                        {
                            format!(
                                "(chalk_wide_compare({left_value}, {right}, {}, {}) {op} 0)",
                                integer.bits, integer.signed
                            )
                        } else {
                            format!("({left_value} {op} {right})")
                        };
                        self.temporary(Type::Bool, &comparison)
                    } else {
                        self.integer_operation(op, left.ty, &left_value, right_type, &right)
                    }
                }
            }
            E::Call(id, arguments) => {
                let mut values = Vec::new();
                for argument in arguments {
                    let value = self.expression(argument);
                    values.push(self.temporary(argument.ty, &value));
                }
                let call = format!(
                    "{}({})",
                    self.program.functions[*id].symbol,
                    values.join(", ")
                );
                if expression.ty == Type::Void {
                    self.line(&format!("{call};"));
                    String::new()
                } else {
                    self.temporary(expression.ty, &call)
                }
            }
            E::Numeric(name, arguments) => {
                let mut values = Vec::new();
                for argument in arguments {
                    let value = self.expression(argument);
                    values.push(self.temporary(argument.ty, &value));
                }
                if name == "is_ok" {
                    self.temporary(Type::Bool, &format!("({}.error == 0)", values[0]))
                } else if name == "value_or" {
                    let Type::Integer(integer) = expression.ty else {
                        unreachable!()
                    };
                    self.temporary(
                        expression.ty,
                        &format!(
                            "({}.error == 0 ? {} : {})",
                            values[0],
                            integer.decode(&format!("{}.bits", values[0])),
                            values[1]
                        ),
                    )
                } else {
                    let Type::Integer(integer) = arguments[0].ty else {
                        unreachable!()
                    };
                    let (mode, op) = name.split_once('_').unwrap();
                    let symbol = match op {
                        "add" => "+",
                        "sub" => "-",
                        "mul" => "*",
                        "div" => "/",
                        "rem" => "%",
                        "shl" => "<<",
                        "shr" => ">>",
                        "neg" => "neg",
                        _ => unreachable!(),
                    };
                    let mode = match mode {
                        "checked" => 0,
                        "wrapping" => 1,
                        "saturating" => 2,
                        _ => unreachable!(),
                    };
                    let right_type = match arguments.get(1).map(|arg| arg.ty).unwrap_or(Type::I32) {
                        Type::Integer(integer) => integer,
                        _ => unreachable!(),
                    };
                    let runtime = integer.runtime();
                    let call = format!(
                        "{runtime}_number_mode({}, {}, {}, {}, {}, {mode})",
                        crate::integer::operation(symbol),
                        integer.operand(&values[0], integer.bits > 64),
                        right_type
                            .operand(values.get(1).map_or("0", String::as_str), integer.bits > 64),
                        integer.bits,
                        integer.signed
                    );
                    if mode == 0 {
                        self.temporary(expression.ty, &call)
                    } else {
                        self.temporary(
                            expression.ty,
                            &integer.decode(&format!("{runtime}_require_number({call})")),
                        )
                    }
                }
            }
            E::Assign(id, value) => {
                let value = self.expression(value);
                self.line(&format!("chalk_v{id} = {value};"));
                String::new()
            }
        }
    }

    fn integer_operation(
        &mut self,
        op: &str,
        ty: Type,
        left: &str,
        right_type: Type,
        right: &str,
    ) -> String {
        let Type::Integer(integer) = ty else {
            unreachable!()
        };
        let Type::Integer(right_type) = right_type else {
            unreachable!()
        };
        let runtime = integer.runtime();
        let arguments = format!(
            "{}, {}, {}, {}, {}",
            crate::integer::operation(op),
            integer.operand(left, integer.bits > 64),
            right_type.operand(right, integer.bits > 64),
            integer.bits,
            integer.signed
        );
        let call = if self.runtime_checks {
            format!("{runtime}_require_number({runtime}_calculate({arguments}))")
        } else {
            format!("{runtime}_unchecked_calculate({arguments}).bits")
        };
        self.temporary(ty, &integer.decode(&call))
    }
}

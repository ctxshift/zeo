use super::{E, Emitter, Expression, Type, c_type};
use std::borrow::Cow;
use std::fmt::Write as _;

fn octal_escape(bytes: &[u8]) -> String {
    let mut encoded = String::with_capacity(bytes.len() * 4);
    for byte in bytes {
        let _ = write!(encoded, "\\{byte:03o}");
    }
    encoded
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PlaceAccess {
    Read,
    Write,
}

impl PlaceAccess {
    fn from_mutable(mutable: bool) -> Self {
        if mutable { Self::Write } else { Self::Read }
    }
}

impl Emitter<'_> {
    pub(super) fn panic_site(&self, offset: Option<usize>) -> Cow<'static, str> {
        if self.report_panic_source
            && let (Some(mapping), Some(offset)) = (self.source_mapping, offset)
            && let Some(path) = mapping.panic_path()
        {
            return Cow::Owned(format!("\"{path}\", {}", mapping.line(offset)));
        }
        Cow::Borrowed("NULL, 0")
    }

    pub(super) fn panic_if(&mut self, condition: &str, message: &str, offset: Option<usize>) {
        let site = self.panic_site(offset);
        self.line(&format!(
            "if ({condition}) zeo_runtime_panic(\"Zeo panic: {message}\\n\", {site});"
        ));
    }

    fn array_bounds_check(
        &mut self,
        value: &str,
        integer: crate::arithmetic::integer::Integer,
        site: &crate::check::ArrayIndex,
    ) {
        if !self.runtime_checks {
            return;
        }
        let length = site.length;
        let invalid = if integer.bits > 64 {
            format!("{value}.hi != 0 || {value}.lo >= UINT64_C({length})")
        } else {
            format!("(uint64_t){value} >= UINT64_C({length})")
        };
        if let Some(mapping) = self.source_mapping {
            self.output.push_str(&mapping.directive(site.offset));
        }
        let location = self.panic_site(Some(site.offset));
        writeln!(
            self.output,
            "if ({invalid}) zeo_bounds_failure({location});"
        )
        .expect("writing to a string cannot fail");
        if self.source_mapping.is_some() && self.mapping.is_empty() {
            // Async scaffolding has no default source directive to restore.
            self.output.push_str(super::GENERATED_LINE);
        }
    }

    fn packed_projection(&self, expression: &Expression) -> bool {
        match &expression.kind {
            E::Field(base, _) => {
                self.program
                    .types
                    .representation(base.ty)
                    .is_some_and(|r| r.packed)
                    || self.packed_projection(base)
            }
            E::Index(base, _, _) | E::Reference(base, _) => self.packed_projection(base),
            _ => false,
        }
    }

    fn packed_byte_address(&mut self, expression: &Expression, access: PlaceAccess) -> String {
        let (ptr_type, void_ptr) = match access {
            PlaceAccess::Write => ("uint8_t *", "void *"),
            PlaceAccess::Read => ("uint8_t const *", "void const *"),
        };
        match &expression.kind {
            E::Reference(inner, _) => self.packed_byte_address(inner, access),
            E::Field(base, index) => {
                let base_ptr = if self.packed_projection(base) {
                    self.packed_byte_address(base, access)
                } else {
                    let mut unwrapped = base.as_ref();
                    while let E::Reference(next, _) = &unwrapped.kind {
                        unwrapped = next.as_ref();
                    }
                    if let E::Deref(inner) = &unwrapped.kind {
                        let inner_value = self.expression(inner);
                        let inner_value = self.temporary(inner.ty, &inner_value);
                        self.temporary_c(
                            ptr_type,
                            &format!("({ptr_type})({void_ptr})({inner_value})"),
                        )
                    } else {
                        let base_place = self.place(unwrapped, access);
                        self.temporary_c(
                            ptr_type,
                            &format!("({ptr_type})({void_ptr})&({base_place})"),
                        )
                    }
                };
                if self.program.types.is_transparent(base.ty) {
                    base_ptr
                } else {
                    let member = self.member(base.ty, *index);
                    let base_c = c_type(base.ty);
                    self.temporary_c(
                        ptr_type,
                        &format!("{base_ptr} + offsetof({base_c}, {member})"),
                    )
                }
            }
            E::Index(base, index, site) => {
                let base_ptr = self.packed_byte_address(base, access);
                let value = self.expression(index);
                let value = self.temporary(index.ty, &value);
                let Type::Integer(integer) = index.ty else {
                    unreachable!()
                };
                self.array_bounds_check(&value, integer, site);
                let value = if integer.bits > 64 {
                    format!("{value}.lo")
                } else {
                    value
                };
                let element_c = c_type(expression.ty);
                if site.length == 0 {
                    self.temporary_c(
                        ptr_type,
                        &format!("{base_ptr} + ((uintptr_t){value}) * sizeof({element_c})"),
                    )
                } else {
                    let base_c = c_type(base.ty);
                    self.temporary_c(
                        ptr_type,
                        &format!(
                            "{base_ptr} + offsetof({base_c}, items) + ((uintptr_t){value}) * sizeof({element_c})"
                        ),
                    )
                }
            }
            _ => unreachable!("packed_byte_address requires a packed projection"),
        }
    }

    pub(super) fn expression(&mut self, expression: &Expression) -> String {
        if let Some(operands) = expression.diverging_call_prefix() {
            for operand in operands {
                let value = self.expression(operand);
                if !value.is_empty() {
                    self.line(&format!("(void)({value});"));
                }
            }
            return String::new();
        }
        match &expression.kind {
            E::Static(id) => self.program.statics[*id].symbol.clone(),
            E::Permission { value, .. } => {
                self.expression(value);
                String::new()
            }
            E::Interior(op, args) => self.interior_operation(*op, args, expression.ty),
            E::Sync(op, args) => {
                self.sync_operation(*op, args, expression.ty, expression.source_offset)
            }
            E::HostOs(op, args) => self.host_os_operation(*op, args, expression.ty),
            E::Net(op, args) => self.net_operation(*op, args, expression.ty),
            E::Cpu(op, args, _) => self.cpu_operation(*op, args, expression.ty),
            E::TaskCreate(id, args) => self.create_task(*id, args, expression.ty),
            E::Cancellation(op, args) => self.cancellation_operation(*op, args, expression.ty),
            E::Task(op, args) => self.task_operation(*op, args, expression.ty),
            E::ScopedTasks(args) => self.scoped_tasks(args, expression.ty),
            E::Await(value) => self.await_task(value, expression.ty),
            E::Yield => self.yield_task(),
            E::Closure(captures) => {
                let mut fields = Vec::new();
                for capture in captures {
                    let value = self.expression(capture);
                    fields.push(self.temporary(capture.ty, &value));
                }
                if fields.is_empty() {
                    fields.push("0".into());
                }
                self.temporary(expression.ty, &format!("{{ {} }}", fields.join(", ")))
            }
            E::ClosureCall {
                function,
                environment,
                arguments,
            } => {
                let value = self.expression(environment);
                let value = self.temporary(environment.ty, &value);
                let captures = self
                    .program
                    .types
                    .closure(environment.ty)
                    .unwrap()
                    .captures
                    .len();
                let mut values: Vec<_> = (0..captures).map(|i| format!("{value}.f{i}")).collect();
                for argument in arguments {
                    let value = self.expression(argument);
                    values.push(self.temporary(argument.ty, &value));
                }
                let callee_name = if self.inlined_callees.contains(function) {
                    format!("{}__inline", self.program.functions[*function].symbol)
                } else {
                    self.program.functions[*function].symbol.clone()
                };
                let call = format!("{callee_name}({})", values.join(", "));
                if expression.ty == Type::Void {
                    self.line(&format!("{call};"));
                    String::new()
                } else {
                    self.temporary(expression.ty, &call)
                }
            }
            E::OwnView {
                data,
                view,
                methods,
                release,
            } => {
                let value = self.expression(data);
                let value = self.temporary(data.ty, &value);
                let table = self.table_name(*view, methods);
                let release = self.release_name(*release);
                self.temporary(
                    expression.ty,
                    &format!(
                        "{{ &{value}.slot->payload.value, {value}.slot, &{table}, {release} }}"
                    ),
                )
            }
            E::BorrowView(data) => {
                let value = self.expression(data);
                let value = self.temporary(data.ty, &value);
                self.temporary(
                    expression.ty,
                    &format!("{{ {value}->data, {value}->table }}"),
                )
            }
            E::ReleaseView(data) => {
                let value = self.expression(data);
                let value = self.temporary(data.ty, &value);
                self.line(&format!("{value}.release({value}.slot);"));
                String::new()
            }
            E::View { data, methods } => {
                let name = self.table_name(expression.ty, methods);
                let data = self.expression(data);
                self.temporary(
                    expression.ty,
                    &format!("({}){{ {data}, &{name} }}", c_type(expression.ty)),
                )
            }
            E::DynamicCall {
                view,
                slot,
                arguments,
            } => {
                let value = self.expression(view);
                let value = self.temporary(view.ty, &value);
                let mut values = vec![format!("{value}.data")];
                for argument in arguments {
                    let value = self.expression(argument);
                    values.push(self.temporary(argument.ty, &value));
                }
                let call = format!("{value}.table->m{slot}({})", values.join(", "));
                if expression.ty == Type::Void {
                    self.line(&format!("{call};"));
                    String::new()
                } else {
                    self.temporary(expression.ty, &call)
                }
            }
            E::PointerSentinel(address) => {
                if *address != 0
                    && matches!(expression.ty, Type::Aggregate(key)
                        if matches!(self.program.types.get(key), crate::aggregate::Shape::Callback { .. }))
                {
                    let result = self.temporary(expression.ty, "NULL");
                    self.line(&format!(
                        "_Static_assert(sizeof({result}) == sizeof(void *), \"callback and raw pointer sizes must match\");"
                    ));
                    self.line(&format!(
                        "zeo_callback_from_address(&{result}, (uintptr_t)UINT64_C({address}));"
                    ));
                    result
                } else {
                    self.static_initial(expression)
                }
            }
            E::FunctionPointer(id) => format!("&{}", self.program.functions[*id].symbol),
            E::CallbackCall { callee, arguments } => {
                let callee_expr = self.expression(callee);
                let callee_temp = self.temporary(callee.ty, &callee_expr);
                let mut values = Vec::new();
                for argument in arguments {
                    let value = self.expression(argument);
                    values.push(self.temporary(argument.ty, &value));
                }
                self.panic_if(
                    &format!("{callee_temp} == NULL"),
                    "null callback invocation",
                    expression.source_offset,
                );
                let call = format!("{callee_temp}({})", values.join(", "));
                if expression.ty == Type::Void {
                    self.line(&format!("{call};"));
                    if self.strict_float_boundaries {
                        self.line("zeo_float_environment();");
                    }
                    String::new()
                } else {
                    let result = self.temporary(expression.ty, &call);
                    if self.strict_float_boundaries {
                        self.line("zeo_float_environment();");
                    }
                    result
                }
            }
            E::Reference(value, _) => self.expression(value),
            E::Try(value, result, cleanup, location) => {
                let checked = self.expression(value);
                let checked = self.temporary(value.ty, &checked);
                let is_result = self.program.types.result_parts(*result).is_some();
                let fail_tag = i32::from(is_result);
                self.line(&format!("if ({checked}.tag == {fail_tag}) {{"));
                if let Some(location) = location {
                    let message = format!("Zeo test failure at {location}\n");
                    let encoded = octal_escape(message.as_bytes());
                    self.line(&format!(
                        "#if !(defined(__wasm__) && !defined(__wasi__))\nfputs(\"{encoded}\", stderr); fflush(stderr);\n#endif"
                    ));
                }
                let failure = self.storage(*result);
                self.line(&format!("{failure}.tag = {fail_tag};"));
                if let Some((_, error_ty)) = self.program.types.result_parts(*result) {
                    if error_ty == Type::Void {
                        self.line(&format!("{failure}.payload.zeo_empty = 0;"));
                    } else {
                        self.line(&format!("{failure}.payload.v1 = {checked}.payload.v1;"));
                    }
                } else {
                    self.line(&format!("{failure}.payload.zeo_empty = 0;"));
                }
                self.statements(cleanup);
                self.finish_task_or_return(&failure);
                self.line("}");
                if expression.ty == Type::Void {
                    String::new()
                } else if is_result {
                    format!("{checked}.payload.v0.f0")
                } else {
                    format!("{checked}.payload.v1.f0")
                }
            }
            E::If {
                condition,
                yes,
                no,
                diverges,
                ..
            } => {
                let result = (!*diverges && expression.ty != Type::Void)
                    .then(|| self.storage(expression.ty));
                if matches!(condition.kind, E::Bool(true))
                    && crate::check::Statement::runtime_is_empty(&no.statements)
                    && no.tail.is_none()
                    && no.cleanup.is_empty()
                {
                    self.line("{");
                    self.emit_expr_block(yes, result.as_deref());
                    self.line("}");
                } else {
                    let condition = self.expression(condition);
                    self.line(&format!("if ({condition}) {{"));
                    self.emit_expr_block(yes, result.as_deref());
                    self.line("} else {");
                    self.emit_expr_block(no, result.as_deref());
                    self.line("}");
                }
                result.unwrap_or_default()
            }
            E::Match {
                value,
                arms,
                diverges,
            } => {
                let result = (!*diverges && expression.ty != Type::Void)
                    .then(|| self.storage(expression.ty));
                self.emit_match(value, arms, result.as_deref());
                result.unwrap_or_default()
            }
            E::Discard(value) => {
                let value = self.expression(value);
                if !value.is_empty() {
                    self.line(&format!("(void)({value});"));
                }
                String::new()
            }
            E::Variant(tag, payload) => {
                let result = self.storage(expression.ty);
                self.line(&format!("{result}.tag = {tag};"));
                if let Some(payload) = payload {
                    let value = self.expression(payload);
                    self.line(&format!("{result}.payload.v{tag} = {value};"));
                } else {
                    self.line(&format!("{result}.payload.zeo_empty = 0;"));
                }
                result
            }
            E::Aggregate(fields) => {
                if self.program.types.is_transparent(expression.ty) {
                    let value = self.expression(&fields[0].1);
                    let result = self.storage(expression.ty);
                    self.line(&format!("{result} = {value};"));
                    return result;
                }
                let result = self.storage(expression.ty);
                let Type::Aggregate(key) = expression.ty else {
                    unreachable!()
                };
                let array = matches!(
                    self.program.types.get(key),
                    crate::aggregate::Shape::Array { .. }
                );
                if fields.is_empty() {
                    self.line(&format!("{result}.zeo_empty = 0;"));
                }
                for (i, field) in fields {
                    let value = self.expression(field);
                    if value.is_empty() {
                        // A diverging field emits control flow without a value to store.
                        continue;
                    }
                    let member = if array {
                        format!("items[{i}]")
                    } else {
                        self.member(expression.ty, *i)
                    };
                    self.line(&format!("{result}.{member} = {value};"));
                }
                result
            }
            E::Repeat(value, length) => {
                let result = self.storage(expression.ty);
                let initial = self.expression(value);
                if initial.is_empty() {
                    return result;
                }
                let initial = self.temporary(value.ty, &initial);
                if *length == 0 {
                    self.line(&format!("{result}.zeo_empty = 0;"));
                } else {
                    self.line(&format!("for (uintptr_t zeo_i = 0; zeo_i < {length}; ++zeo_i) {result}.items[zeo_i] = {initial};"));
                }
                result
            }
            E::Field(_, _) | E::Index(_, _, _) | E::SliceIndex(_, _) | E::RawPtrIndex(_, _) => {
                self.place(expression, PlaceAccess::Read)
            }
            E::Memory(op, arguments) => {
                self.memory(*op, arguments, expression.ty, expression.source_offset)
            }
            E::Borrow(place) => {
                let place = self.place(
                    place,
                    PlaceAccess::from_mutable(
                        self.program.types.reference_parts(expression.ty).unwrap().1,
                    ),
                );
                format!("&({place})")
            }
            E::BorrowTemp(inner) => {
                let value = self.expression(inner);
                let temp = self.temporary(inner.ty, &value);
                format!("&({temp})")
            }
            E::OrderTest(op, inner) => {
                let value = self.expression(inner);
                let temp = self.temporary(inner.ty, &value);
                self.temporary(Type::Bool, &format!("({temp}.tag {op} 1)"))
            }
            E::Deref(value) => {
                let value = self.expression(value);
                format!("(*({value}))")
            }
            E::Comptime(..) => unreachable!("comptime must finish before C emission"),
            E::Bool(value) => value.to_string(),
            E::Integer(value) => {
                let Type::Integer(integer) = expression.ty else {
                    unreachable!()
                };
                integer.literal(value)
            }
            E::Float(value) => {
                let Type::Float(bits) = expression.ty else {
                    unreachable!()
                };
                let bits = bits.bits();
                format!("zeo_f{bits}_literal(UINT{bits}_C({value}))")
            }
            E::String(bytes) => {
                // C11 only guarantees support for 4095 characters in a string literal.
                if bytes.len() > 4095 {
                    let name = format!("zeo_text_{}", self.next);
                    self.next += 1;
                    let mut data = String::new();
                    for chunk in bytes.chunks(32) {
                        data.push('\n');
                        for byte in chunk {
                            let _ = write!(data, "{byte},");
                        }
                    }
                    self.line(&format!("static const uint8_t {name}[] = {{{data}\n0}};"));
                    return self.temporary(expression.ty, &format!("{{{name}, {}}}", bytes.len()));
                }
                let encoded = octal_escape(bytes);
                self.temporary(
                    expression.ty,
                    &format!("{{(uint8_t const*)\"{encoded}\", {}}}", bytes.len()),
                )
            }
            E::Void => String::new(),
            E::Local(id) => self.local_name(*id),
            E::Not(inner) => {
                let inner = self.expression(inner);
                format!("(!({inner}))")
            }
            E::Unary(op, inner) => {
                let operand = self.expression(inner);
                if let Type::Float(bits) = inner.ty {
                    if self.float_mode.is_fast() {
                        let operand = self.temporary(inner.ty, &operand);
                        return self.temporary(inner.ty, &format!("(-({operand}))"));
                    }
                    let bits = bits.bits();
                    return self.temporary(inner.ty, &format!("zeo_f{bits}_neg({operand})"));
                }
                if op == "~"
                    && let Type::Integer(integer) = inner.ty
                    && !integer.signed
                    && matches!(integer.bits, 8 | 16 | 32 | 64)
                {
                    return self
                        .temporary(inner.ty, &format!("(({})(~({operand})))", integer.c_type()));
                }
                let op = if op == "-" { "neg" } else { op };
                self.integer_operation(
                    op,
                    inner.ty,
                    &operand,
                    Type::I32,
                    "0",
                    expression.source_offset,
                )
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
                    let constant_shift = match &right.kind {
                        E::Integer(value) => value.parse::<u8>().ok(),
                        _ => None,
                    };
                    let right = self.expression(right);
                    let right = self.temporary(right_type, &right);
                    if let Type::Float(bits) = left.ty {
                        if self.float_mode.is_fast() {
                            return self
                                .temporary(expression.ty, &format!("({left_value} {op} {right})"));
                        }
                        let bits = bits.bits();
                        let (kind, operation) = match op.as_str() {
                            "==" => ("compare", 0),
                            "!=" => ("compare", 1),
                            "<" => ("compare", 2),
                            "<=" => ("compare", 3),
                            ">" => ("compare", 4),
                            ">=" => ("compare", 5),
                            op => ("binary", crate::arithmetic::integer::operation(op)),
                        };
                        return self.temporary(
                            expression.ty,
                            &format!("zeo_f{bits}_{kind}({operation}, {left_value}, {right})"),
                        );
                    }
                    if expression.ty == Type::Bool {
                        let comparison = if self.program.types.memory_kind(left.ty)
                            == Some(crate::memory::Kind::Text)
                        {
                            match op.as_str() {
                                "==" => format!("zeo_slices_equal({left_value}, {right})"),
                                "!=" => format!("(!zeo_slices_equal({left_value}, {right}))"),
                                _ => format!("(zeo_slices_cmp({left_value}, {right}) {op} 1)"),
                            }
                        } else if self.program.types.reference_parts(left.ty).is_some_and(
                            |(inner, _)| {
                                self.program.types.memory_kind(inner)
                                    == Some(crate::memory::Kind::String)
                            },
                        ) {
                            let left_slice = self.temporary_c(
                                "zeo_slice",
                                &format!("{{ {left_value}->data, {left_value}->length }}"),
                            );
                            let right_slice = self.temporary_c(
                                "zeo_slice",
                                &format!("{{ {right}->data, {right}->length }}"),
                            );
                            match op.as_str() {
                                "==" => format!("zeo_slices_equal({left_slice}, {right_slice})"),
                                "!=" => {
                                    format!("(!zeo_slices_equal({left_slice}, {right_slice}))")
                                }
                                _ => {
                                    format!("(zeo_slices_cmp({left_slice}, {right_slice}) {op} 1)")
                                }
                            }
                        } else if self.program.types.is_builtin_unit_enum(left.ty).is_some() {
                            format!("({left_value}.tag {op} {right}.tag)")
                        } else if let Type::Integer(integer) = left.ty
                            && integer.bits > 64
                        {
                            format!(
                                "(zeo_wide_compare({left_value}, {right}, {}, {}) {op} 0)",
                                integer.bits, integer.signed
                            )
                        } else {
                            format!("({left_value} {op} {right})")
                        };
                        self.temporary(Type::Bool, &comparison)
                    } else {
                        if op == ">>"
                            && let Type::Integer(integer) = left.ty
                            && !integer.signed
                            && matches!(integer.bits, 8 | 16 | 32 | 64)
                            && constant_shift.is_some_and(|count| count < integer.bits)
                        {
                            return self.temporary(left.ty, &format!("({left_value} >> {right})"));
                        }
                        if matches!(op.as_str(), "&" | "|" | "^")
                            && let Type::Integer(integer) = left.ty
                            && !integer.signed
                            && matches!(integer.bits, 8 | 16 | 32 | 64)
                        {
                            return self.temporary(
                                left.ty,
                                &format!("(({})({left_value} {op} {right}))", integer.c_type()),
                            );
                        }
                        self.integer_operation(
                            op,
                            left.ty,
                            &left_value,
                            right_type,
                            &right,
                            expression.source_offset,
                        )
                    }
                }
            }
            E::Call(id, arguments) => {
                let mut values = Vec::new();
                for argument in arguments {
                    let value = self.expression(argument);
                    values.push(self.temporary(argument.ty, &value));
                }
                let restore_float_env = self.strict_float_boundaries
                    && self.program.functions[*id].boundary
                        == Some(crate::syntax::Boundary::Import);
                let callee_name = if self.inlined_callees.contains(id) {
                    format!("{}__inline", self.program.functions[*id].symbol)
                } else {
                    self.program.functions[*id].symbol.clone()
                };
                let call = format!("{callee_name}({})", values.join(", "));
                if expression.ty == Type::Void {
                    self.line(&format!("{call};"));
                    if restore_float_env {
                        self.line("zeo_float_environment();");
                    }
                    String::new()
                } else {
                    let result = self.temporary(expression.ty, &call);
                    if restore_float_env {
                        self.line("zeo_float_environment();");
                    }
                    result
                }
            }
            E::TestExpect(condition, location) => {
                let value = self.expression(condition);
                let value = self.temporary(condition.ty, &value);
                let message = format!("Zeo test assertion failed at {location}\n");
                let encoded = octal_escape(message.as_bytes());
                self.line(&format!(
                    "#if defined(__wasm__) && !defined(__wasi__)\nif (!{value}) {{ __builtin_trap(); }}\n#else\nif (!{value}) {{ fputs(\"{encoded}\", stderr); fflush(stderr); _Exit(101); }}\n#endif"
                ));
                String::new()
            }
            E::ConvertedLiteral(mode, value, error, _) => {
                let number = crate::arithmetic::convert::Number::from_type(value.ty).unwrap();
                let value = self.expression(value);
                let value = self.temporary(number.ty(), &value);
                if mode.checked() {
                    let result = self.storage(expression.ty);
                    if *error {
                        self.line(&format!(
                            "{result}.tag = 0; {result}.payload.zeo_empty = 0;"
                        ));
                    } else {
                        self.line(&format!(
                            "{result}.tag = 1; {result}.payload.v1.f0 = {value};"
                        ));
                    }
                    result
                } else {
                    if *mode == crate::arithmetic::convert::Mode::Assert {
                        let site = self.panic_site(expression.source_offset);
                        self.line(&format!(
                            "zeo_require_conversion({}, {site});",
                            u8::from(*error)
                        ));
                    }
                    value
                }
            }
            E::Convert(mode, target, value) => {
                use crate::arithmetic::convert::{Mode, Number};
                let source = Number::from_type(value.ty).unwrap();
                let value = self.expression(value);
                let value = self.temporary(source.ty(), &value);
                if let (Number::Integer(source), Number::Integer(target)) = (source, *target)
                    && *mode == Mode::Truncate
                    && !source.signed
                    && !target.signed
                    && matches!(source.bits, 8 | 16 | 32 | 64)
                    && matches!(target.bits, 8 | 16 | 32 | 64)
                {
                    return self
                        .temporary(expression.ty, &format!("(({}){value})", target.c_type()));
                }
                if let (Number::Integer(source), Number::Integer(target)) = (source, *target)
                    && *mode == Mode::Assert
                    && source.signed
                    && !target.signed
                    && source.bits == target.bits
                    && source.bits <= 64
                {
                    let site = self.panic_site(expression.source_offset);
                    self.line(&format!("zeo_require_conversion({value} < 0, {site});"));
                    return self
                        .temporary(expression.ty, &format!("(({}){value})", target.c_type()));
                }
                let call =
                    if let (Number::Integer(source), Number::Integer(target)) = (source, *target) {
                        format!(
                            "zeo_convert_integer({}, {}, {}, {}, {}, {})",
                            source.operand(&value, true),
                            source.bits,
                            source.signed,
                            target.bits,
                            target.signed,
                            *mode == Mode::Truncate
                        )
                    } else {
                        let input = match source {
                            Number::Integer(integer) => format!(
                                "zeo_conversion_integer({}, {}, {})",
                                integer.operand(&value, true),
                                integer.bits,
                                integer.signed
                            ),
                            Number::Float(format) => format!(
                                "zeo_conversion_float((uint64_t){}_bits({value}), {})",
                                source.runtime(),
                                format.bits()
                            ),
                        };
                        let rounding = if let Mode::Round(rounding) = mode {
                            rounding.code()
                        } else {
                            0
                        };
                        format!(
                            "zeo_convert_number({input}, {}, {}, {}, {}, {rounding})",
                            target.width(),
                            target.signed(),
                            matches!(target, Number::Float(_)),
                            !matches!(mode, Mode::Round(_))
                        )
                    };
                let converted = self.temporary_c("zeo_wide_number", &call);
                let bits = if target.wide() {
                    format!("{converted}.bits")
                } else {
                    format!("{converted}.bits.lo")
                };
                if mode.checked() {
                    let result = self.storage(expression.ty);
                    self.line(&format!(
                        "if ({converted}.error) {{ {result}.tag = 0; {result}.payload.zeo_empty = 0; }} else {{ {result}.tag = 1; {result}.payload.v1.f0 = {}; }}",
                        target.decode(&bits)
                    ));
                    result
                } else {
                    if *mode == Mode::Assert {
                        let site = self.panic_site(expression.source_offset);
                        self.line(&format!(
                            "zeo_require_conversion({converted}.error, {site});"
                        ));
                    }
                    self.temporary(expression.ty, &target.decode(&bits))
                }
            }
            E::Numeric(name, arguments) => {
                let mut values = Vec::new();
                for argument in arguments {
                    let value = self.expression(argument);
                    values.push(self.temporary(argument.ty, &value));
                }
                if crate::arithmetic::bitops::Operation::parse(name).is_some() {
                    let Type::Integer(integer) = arguments[0].ty else {
                        unreachable!()
                    };
                    let call = format!("zeo_{name}({}, {})", values.join(", "), integer.bits);
                    return self.temporary(expression.ty, &call);
                }
                if name == "to_bits" {
                    let Type::Float(format) = arguments[0].ty else {
                        unreachable!()
                    };
                    return self.temporary(
                        expression.ty,
                        &format!("zeo_f{}_bits({})", format.bits(), values[0]),
                    );
                }
                if name == "from_bits" {
                    let Type::Float(format) = expression.ty else {
                        unreachable!()
                    };
                    return self.temporary(
                        expression.ty,
                        &format!("zeo_f{}_literal({})", format.bits(), values[0]),
                    );
                }
                if let Type::Float(bits) = arguments[0].ty {
                    let bits = bits.bits();
                    let call = if name == "fma" {
                        format!("zeo_f{bits}_fma({})", values.join(", "))
                    } else {
                        let op = match name.as_str() {
                            "is_nan" => 0,
                            "is_inf" => 1,
                            "signbit" => 2,
                            _ => unreachable!(),
                        };
                        format!("zeo_f{bits}_classify({op}, {})", values[0])
                    };
                    return self.temporary(expression.ty, &call);
                }
                if name == "is_ok" {
                    self.temporary(Type::Bool, &format!("({}.tag == 1)", values[0]))
                } else if name == "value_or" {
                    self.temporary(
                        expression.ty,
                        &format!(
                            "({}.tag == 1 ? {}.payload.v1.f0 : {})",
                            values[0], values[0], values[1]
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
                    let Type::Integer(right_type) =
                        arguments.get(1).map_or(Type::I32, |arg| arg.ty)
                    else {
                        unreachable!();
                    };
                    if mode == 1
                        && !integer.signed
                        && matches!(integer.bits, 8 | 16 | 32 | 64)
                        && matches!(op, "add" | "sub" | "mul")
                    {
                        return self.temporary(
                            expression.ty,
                            &format!(
                                "(({})({} {symbol} {}))",
                                integer.c_type(),
                                values[0],
                                values[1]
                            ),
                        );
                    }
                    let runtime = integer.runtime();
                    let call = format!(
                        "{runtime}_number_mode({}, {}, {}, {}, {}, {mode})",
                        crate::arithmetic::integer::operation(symbol),
                        integer.operand(&values[0], integer.bits > 64),
                        right_type
                            .operand(values.get(1).map_or("0", String::as_str), integer.bits > 64),
                        integer.bits,
                        integer.signed
                    );
                    if mode == 0 {
                        let outcome = self.temporary_c(&format!("{runtime}_number"), &call);
                        let result = self.storage(expression.ty);
                        self.line(&format!(
                            "if ({outcome}.error) {{ {result}.tag = 0; {result}.payload.zeo_empty = 0; }} else {{ {result}.tag = 1; {result}.payload.v1.f0 = {}; }}",
                            integer.decode(&format!("{outcome}.bits"))
                        ));
                        result
                    } else {
                        let site = self.panic_site(expression.source_offset);
                        self.temporary(
                            expression.ty,
                            &integer.decode(&format!("{runtime}_require_number({call}, {site})")),
                        )
                    }
                }
            }
            E::Assign(place, value) => {
                let value = self.expression(value);
                let value = self.temporary(place.ty, &value);
                if self.packed_projection(place) {
                    let target_ptr = self.packed_byte_address(place, PlaceAccess::Write);
                    self.line(&format!(
                        "memcpy({target_ptr}, &({value}), sizeof({value}));"
                    ));
                } else {
                    let target = self.place(place, PlaceAccess::Write);
                    let target = self
                        .temporary_c(&format!("{} *", c_type(place.ty)), &format!("&({target})"));
                    self.line(&format!("*{target} = {value};"));
                }
                String::new()
            }
            E::CompoundAssign(op, place, value) => {
                let right_type = value.ty;
                let constant_shift = match &value.kind {
                    E::Integer(val) => val.parse::<u8>().ok(),
                    _ => None,
                };
                let rhs = self.expression(value);
                let rhs = self.temporary(right_type, &rhs);
                let packed = self.packed_projection(place);
                let (packed_ptr, target_ptr, current) = if packed {
                    let packed_ptr = self.packed_byte_address(place, PlaceAccess::Write);
                    let current = self.storage(place.ty);
                    self.line(&format!(
                        "memcpy(&({current}), {packed_ptr}, sizeof({current}));"
                    ));
                    (Some(packed_ptr), None, current)
                } else {
                    let target = self.place(place, PlaceAccess::Write);
                    let target_ptr = self
                        .temporary_c(&format!("{} *", c_type(place.ty)), &format!("&({target})"));
                    let current = self.temporary(place.ty, &format!("*{target_ptr}"));
                    (None, Some(target_ptr), current)
                };
                let updated = if let Type::Float(bits) = place.ty {
                    if self.float_mode.is_fast() {
                        let c_op = op.strip_suffix('=').unwrap_or(op);
                        self.temporary(place.ty, &format!("({current} {c_op} {rhs})"))
                    } else {
                        let bits = bits.bits();
                        let operation = crate::arithmetic::integer::operation(op);
                        self.temporary(
                            place.ty,
                            &format!("zeo_f{bits}_binary({operation}, {current}, {rhs})"),
                        )
                    }
                } else if op == ">>"
                    && let Type::Integer(integer) = place.ty
                    && !integer.signed
                    && matches!(integer.bits, 8 | 16 | 32 | 64)
                    && constant_shift.is_some_and(|count| count < integer.bits)
                {
                    self.temporary(place.ty, &format!("({current} >> {rhs})"))
                } else {
                    self.integer_operation(
                        op,
                        place.ty,
                        &current,
                        right_type,
                        &rhs,
                        expression.source_offset,
                    )
                };
                if let Some(packed_ptr) = packed_ptr {
                    self.line(&format!(
                        "memcpy({packed_ptr}, &({updated}), sizeof({updated}));"
                    ));
                } else if let Some(target_ptr) = target_ptr {
                    self.line(&format!("*{target_ptr} = {updated};"));
                }
                String::new()
            }
        }
    }

    pub(super) fn place(&mut self, expression: &Expression, access: PlaceAccess) -> String {
        match &expression.kind {
            E::SliceIndex(base, index) => {
                let value = self.expression(base);
                let value = self.temporary(base.ty, &value);
                let index_value = self.expression(index);
                let index_value = self.temporary(index.ty, &index_value);
                if self.runtime_checks {
                    self.panic_if(
                        &format!("{index_value} >= {value}.length"),
                        "slice index out of bounds",
                        expression.source_offset,
                    );
                }
                format!("{value}.data[{index_value}]")
            }
            E::RawPtrIndex(base, index) => {
                let ptr = self.expression(base);
                let ptr = self.temporary(base.ty, &ptr);
                let index_value = self.expression(index);
                let index_value = self.temporary(index.ty, &index_value);
                let Type::Integer(integer) = index.ty else {
                    unreachable!()
                };
                let index_expr = if integer.bits > 64 {
                    format!("{index_value}.lo")
                } else {
                    index_value
                };
                format!("{ptr}[{index_expr}]")
            }
            E::Deref(inner) => {
                let inner_value = self.expression(inner);
                let inner_value = self.temporary(inner.ty, &inner_value);
                format!("(*({inner_value}))")
            }
            E::Reference(inner, _) => self.place(inner, access),
            E::Field(base, index) => {
                if self.program.types.is_transparent(base.ty) {
                    if let E::Deref(inner) = &base.kind {
                        let inner_value = self.expression(inner);
                        let inner_value = self.temporary(inner.ty, &inner_value);
                        format!("(*({inner_value}))")
                    } else {
                        let base = self.place(base, access);
                        format!("({base})")
                    }
                } else {
                    let member = self.member(base.ty, *index);
                    if let E::Deref(inner) = &base.kind {
                        let inner_value = self.expression(inner);
                        let inner_value = self.temporary(inner.ty, &inner_value);
                        format!("({inner_value})->{member}")
                    } else {
                        let base = self.place(base, access);
                        format!("({base}).{member}")
                    }
                }
            }
            E::Index(base, index, site) => {
                let packed = self.packed_projection(base);
                let base_type = base.ty;
                let base = self.place(base, access);
                let qualifier = match access {
                    PlaceAccess::Write => "",
                    PlaceAccess::Read => "const ",
                };
                let value = self.expression(index);
                let value = self.temporary(index.ty, &value);
                let Type::Integer(integer) = index.ty else {
                    unreachable!()
                };
                self.array_bounds_check(&value, integer, site);
                let value = if integer.bits > 64 {
                    format!("{value}.lo")
                } else {
                    value
                };
                // No valid element exists here. The guard always exits in checked
                // builds; unchecked invalid indexing has no defined result.
                if packed {
                    if site.length == 0 {
                        format!(
                            "(({} {qualifier}*)(void const *)&({base}))[(uintptr_t){value}]",
                            c_type(expression.ty)
                        )
                    } else {
                        format!("({base}).items[(uintptr_t){value}]")
                    }
                } else {
                    let base = self.temporary_c(
                        &format!("{} {qualifier}*", c_type(base_type)),
                        &format!("&({base})"),
                    );
                    if site.length == 0 {
                        format!(
                            "(({} {qualifier}*)(void const *){base})[(uintptr_t){value}]",
                            c_type(expression.ty)
                        )
                    } else {
                        format!("({base})->items[(uintptr_t){value}]")
                    }
                }
            }
            _ => self.expression(expression),
        }
    }

    pub(super) fn integer_operation(
        &mut self,
        op: &str,
        ty: Type,
        left: &str,
        right_type: Type,
        right: &str,
        offset: Option<usize>,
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
            crate::arithmetic::integer::operation(op),
            integer.operand(left, integer.bits > 64),
            right_type.operand(right, integer.bits > 64),
            integer.bits,
            integer.signed
        );
        let call = if self.runtime_checks {
            let site = self.panic_site(offset);
            format!("{runtime}_require_number({runtime}_calculate({arguments}), {site})")
        } else {
            format!("{runtime}_unchecked_calculate({arguments}).bits")
        };
        self.temporary(ty, &integer.decode(&call))
    }
}

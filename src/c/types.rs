use super::*;

pub(super) fn c_type(ty: Type) -> String {
    match ty {
        Type::Bool => "bool".into(),
        Type::Integer(integer) => integer.c_type(),
        Type::Checked(integer) => format!("{}_number", integer.runtime()),
        Type::Float(format) => format.c_type().into(),
        Type::Void => "void".into(),
        Type::Aggregate(key) => key.c_name(),
    }
}

pub(super) fn signature(function: &Function, separate: bool) -> String {
    let parameters = if function.parameters.is_empty() {
        "void".into()
    } else {
        function
            .parameters
            .iter()
            .map(|(id, ty)| format!("{} zeo_v{id}", c_type(*ty)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "{}{} {}({parameters})",
        if function.boundary == Some(crate::syntax::Boundary::Export) {
            "ZEO_EXPORT "
        } else if function.private && !separate && function.boundary.is_none() {
            "static "
        } else {
            ""
        },
        c_type(function.task.unwrap_or(function.result)),
        function.symbol
    )
}

impl Emitter<'_> {
    pub(super) fn member(&self, ty: Type, index: usize) -> String {
        if self.program.types.representation(ty).is_some()
            && let Type::Aggregate(key) = ty
            && let crate::aggregate::Shape::Record { fields, .. } = self.program.types.get(key)
        {
            return fields[index].name.clone();
        }
        format!("f{index}")
    }

    pub(super) fn definition(&mut self, definition: &crate::aggregate::Definition) {
        use crate::aggregate::Shape;
        let name = definition.key.c_name();
        if let Shape::Interior(kind) = &definition.shape {
            if *kind == crate::interior::Kind::Atomic {
                self.line(&format!("typedef zeo_atomic_i32 {name};"));
            } else {
                self.line(&format!("typedef struct {{ int32_t value; }} {name};"));
            }
            return;
        }
        if let Shape::Cancellation(kind) = &definition.shape {
            let fields = match kind {
                crate::cancellation::Kind::Source => "bool requested;",
                crate::cancellation::Kind::Token => "bool *requested; bool shielded;",
            };
            self.line(&format!("typedef struct {{ {fields} }} {name};"));
            return;
        }
        if let Shape::Task { kind, task } = &definition.shape {
            self.task_definition(&name, *kind, task);
            return;
        }
        if let Shape::Closure(closure) = &definition.shape {
            let fields = if closure.captures.is_empty() {
                "unsigned char empty;".into()
            } else {
                closure
                    .captures
                    .iter()
                    .enumerate()
                    .map(|(i, ty)| format!("{} f{i};", c_type(*ty)))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            self.line(&format!("typedef struct {{ {fields} }} {name};"));
            return;
        }
        if let Shape::OwnedView(view) = &definition.shape {
            self.line(&format!("typedef struct {{ void *data; void *slot; const {}_table *table; void (*release)(void *); }} {name};", c_type(*view)));
            return;
        }
        if let Shape::View(view) = &definition.shape {
            self.view_definition(&name, view);
            return;
        }
        if let Shape::Callback { parameters, result } = &definition.shape {
            let arguments = if parameters.is_empty() {
                "void".into()
            } else {
                parameters
                    .iter()
                    .map(|ty| c_type(*ty))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            self.line(&format!(
                "typedef {} (*{name})({arguments});",
                c_type(*result)
            ));
            return;
        }
        if let Shape::Object { kind, element } = definition.shape {
            self.object_definition(&name, kind, element);
            return;
        }
        if let Shape::Memory(kind) = definition.shape {
            use crate::memory::Kind;
            let storage = match kind {
                Kind::FixedAllocator => "zeo_fixed_allocator",
                Kind::HeapAllocator => "zeo_heap_allocator",
                Kind::Arena => "zeo_arena",
                Kind::Region => "zeo_region",
                Kind::Buffer | Kind::UninitBuffer => "zeo_buffer",
                Kind::Text => "zeo_slice",
                Kind::String | Kind::CString => "zeo_buffer",
                Kind::Slice => "zeo_slice",
                Kind::SliceMut => "zeo_slice_mut",
                Kind::RawPointer => "uint8_t *",
            };
            self.line(&format!("typedef {storage} {name};"));
            return;
        }
        if let Shape::Reference { inner, mutable } = definition.shape {
            self.line(&format!(
                "typedef {} {}*{name};",
                c_type(inner),
                if mutable { "" } else { "const " }
            ));
            return;
        }
        let packed = definition.representation.is_some_and(|r| r.packed);
        if packed {
            self.line("#pragma pack(push, 1)");
        }
        self.line("typedef struct {");
        match &definition.shape {
            Shape::Record { fields, .. } => {
                if fields.is_empty() {
                    self.line("unsigned char zeo_empty;");
                }
                for (i, field) in fields.iter().enumerate() {
                    if i == 0
                        && let Some(alignment) = definition.representation.and_then(|r| r.alignment)
                    {
                        self.line(&format!(
                            "_Alignas(_Alignof({}) > {alignment} ? _Alignof({}) : {alignment})",
                            c_type(field.ty),
                            c_type(field.ty)
                        ));
                    }
                    self.line(&format!(
                        "{} {};",
                        c_type(field.ty),
                        self.member(Type::Aggregate(definition.key), i)
                    ));
                }
            }
            Shape::Tuple(elements) => {
                for (i, ty) in elements.iter().enumerate() {
                    self.line(&format!("{} f{i};", c_type(*ty)));
                }
            }
            Shape::Array { element, length } => {
                if *length == 0 {
                    self.line("unsigned char zeo_empty;");
                } else {
                    self.line(&format!("{} items[{length}];", c_type(*element)));
                }
            }
            Shape::Reference { .. }
            | Shape::Memory(_)
            | Shape::Object { .. }
            | Shape::Callback { .. }
            | Shape::View(_)
            | Shape::OwnedView(_)
            | Shape::Closure(_)
            | Shape::Interior(_)
            | Shape::Cancellation(_)
            | Shape::Task { .. } => unreachable!(),
            Shape::Enumeration { variants, .. } => {
                self.line("uint32_t tag; union { unsigned char zeo_empty;");
                for (tag, variant) in variants.iter().enumerate() {
                    if let Some(ty) = variant.payload {
                        self.line(&format!("{} v{tag};", c_type(ty)));
                    }
                }
                self.line("} payload;");
            }
        }
        self.line(&format!("}} {name};"));
        if packed {
            self.line("#pragma pack(pop)");
        }
    }
}

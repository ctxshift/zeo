use super::{Emitter, Function, Type};
use crate::aggregate::{Shape, Types};
use crate::memory::Kind as MemoryKind;

pub(super) fn c_type(ty: Type) -> String {
    match ty {
        Type::Bool => "bool".into(),
        Type::Integer(integer) => integer.c_type(),
        Type::Float(format) => format.c_type().into(),
        Type::Void => "void".into(),
        Type::Aggregate(key) => key.c_name(),
    }
}

#[derive(PartialEq, Eq)]
enum CParameterType {
    Named(String),
    Pointer { pointee: Box<Self>, read_only: bool },
    Callback(Vec<Self>, Box<Self>),
}

impl CParameterType {
    fn of(types: &Types, ty: Type) -> Self {
        let ty = types.peel_transparent(ty);
        if let Type::Aggregate(key) = ty {
            match types.get(key) {
                Shape::Reference { inner, mutable } => {
                    return Self::Pointer {
                        pointee: Box::new(Self::of(types, *inner)),
                        read_only: !mutable,
                    };
                }
                Shape::RawPtr(inner) => {
                    return Self::Pointer {
                        pointee: Box::new(Self::of(types, *inner)),
                        read_only: false,
                    };
                }
                Shape::Callback { parameters, result } => {
                    return Self::Callback(
                        parameters.iter().map(|ty| Self::of(types, *ty)).collect(),
                        Box::new(Self::of(types, *result)),
                    );
                }
                Shape::Memory(MemoryKind::RawPointer | MemoryKind::SendRawPtr) => {
                    return Self::Pointer {
                        pointee: Box::new(Self::of(types, Types::u8_type())),
                        read_only: false,
                    };
                }
                Shape::Memory(kind) => return Self::Named(memory_storage(*kind).into()),
                _ => {}
            }
        }
        Self::Named(c_type(ty))
    }
}

pub(super) fn compatible_c_parameters(types: &Types, left: Type, right: Type) -> bool {
    left == right || CParameterType::of(types, left) == CParameterType::of(types, right)
}

fn memory_storage(kind: MemoryKind) -> &'static str {
    use crate::memory::Kind;
    match kind {
        Kind::FixedAllocator => "zeo_fixed_allocator",
        Kind::HeapAllocator => "zeo_heap_allocator",
        Kind::Arena => "zeo_arena",
        Kind::Region => "zeo_region",
        Kind::Buffer | Kind::UninitBuffer | Kind::String | Kind::CString => "zeo_buffer",
        Kind::Text | Kind::Slice => "zeo_slice",
        Kind::SliceMut => "zeo_slice_mut",
        Kind::Lease | Kind::LeaseMut => "zeo_lease",
        Kind::RawPointer | Kind::SendRawPtr => "uint8_t *",
        Kind::ExecBuffer => "zeo_exec_buffer",
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Linkage {
    Internal,
    Separate,
}

impl Linkage {
    pub(super) fn from_separate(separate: bool) -> Self {
        if separate {
            Self::Separate
        } else {
            Self::Internal
        }
    }
}

pub(super) fn signature(function: &Function, linkage: Linkage) -> String {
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
        } else if function.private && linkage == Linkage::Internal && function.boundary.is_none() {
            "static "
        } else {
            ""
        },
        c_type(function.task.unwrap_or(function.result)),
        function.symbol
    )
}

pub(super) fn inline_signature(function: &Function) -> String {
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
        "static inline {} {}__inline({parameters})",
        c_type(function.task.unwrap_or(function.result)),
        function.symbol
    )
}

impl Emitter<'_> {
    pub(super) fn member(&self, ty: Type, index: usize) -> String {
        if self.program.types.representation(ty).is_some()
            && let Type::Aggregate(key) = ty
            && let crate::aggregate::Shape::Record {
                fields,
                tuple: false,
                ..
            } = self.program.types.get(key)
        {
            return fields[index].name.clone();
        }
        format!("f{index}")
    }

    pub(super) fn definition(&mut self, definition: &crate::aggregate::Definition) {
        let name = definition.key.c_name();
        if let Shape::Interior(kind) = &definition.shape {
            match kind {
                crate::interior::Kind::Atomic(atomic) => {
                    self.line(&format!("typedef {} {name};", atomic.c_type()));
                }
                crate::interior::Kind::Cell => {
                    self.line(&format!("typedef struct {{ int32_t value; }} {name};"));
                }
            }
            return;
        }
        if let Shape::Sync(kind) = &definition.shape {
            match kind {
                crate::sync::Kind::Mutex => self.line(&format!("typedef zeo_mutex {name};")),
                crate::sync::Kind::RwLock => self.line(&format!("typedef zeo_rwlock {name};")),
                crate::sync::Kind::Condvar => self.line(&format!("typedef zeo_condvar {name};")),
                crate::sync::Kind::Thread => {
                    self.line(&format!("typedef zeo_thread_handle {name};"));
                }
                crate::sync::Kind::MutexValue(inner) => {
                    self.line(&format!(
                        "typedef struct {{ zeo_mutex lock; {} value; }} {name};",
                        c_type(*inner)
                    ));
                }
                crate::sync::Kind::MutexGuard(inner) => {
                    self.line(&format!(
                        "typedef struct {{ zeo_mutex *lock; {} *value; }} {name};",
                        c_type(*inner)
                    ));
                }
                crate::sync::Kind::RwLockValue(inner) => {
                    self.line(&format!(
                        "typedef struct {{ zeo_rwlock lock; {} value; }} {name};",
                        c_type(*inner)
                    ));
                }
                crate::sync::Kind::RwReadGuard(inner) => {
                    self.line(&format!(
                        "typedef struct {{ zeo_rwlock *lock; const {} *value; }} {name};",
                        c_type(*inner)
                    ));
                }
                crate::sync::Kind::RwWriteGuard(inner) => {
                    self.line(&format!(
                        "typedef struct {{ zeo_rwlock *lock; {} *value; }} {name};",
                        c_type(*inner)
                    ));
                }
                crate::sync::Kind::SpinLock(inner) => {
                    self.line(&format!(
                        "typedef struct {{ zeo_atomic_u32 state; {} value; }} {name};",
                        c_type(*inner)
                    ));
                }
                crate::sync::Kind::SpinGuard(inner) => {
                    self.line(&format!(
                        "typedef struct {{ zeo_atomic_u32 *lock; {} *value; }} {name};",
                        c_type(*inner)
                    ));
                }
                crate::sync::Kind::Arc(inner) => {
                    self.line(&format!(
                        "typedef struct {{ zeo_atomic_usize count; {} value; }} {name}_block;",
                        c_type(*inner)
                    ));
                    self.line(&format!(
                        "typedef struct {{ {name}_block *block; }} {name};"
                    ));
                }
                crate::sync::Kind::JoinHandle(result) | crate::sync::Kind::ScopedThread(result) => {
                    let slot_field = if *result == Type::Void {
                        "unsigned char zeo_empty;".into()
                    } else {
                        format!("{} value;", c_type(*result))
                    };
                    self.line(&format!("typedef struct {{ {slot_field} }} {name}_slot;"));
                    self.line(&format!("typedef struct {{ zeo_thread_handle handle; {name}_slot *slot; void *ctx; }} {name};"));
                }
            }
            return;
        }
        if let Shape::HostOs(kind) = &definition.shape {
            let c_name = match kind {
                crate::host_os::Kind::File => "zeo_file",
                crate::host_os::Kind::MappedFile => "zeo_mapped_file",
                crate::host_os::Kind::DynLib => "zeo_dynlib",
            };
            self.line(&format!("typedef {c_name} {name};"));
            return;
        }
        if let Shape::Net(kind) = &definition.shape {
            let c_name = match kind {
                crate::net::Kind::TcpListener => "zeo_tcp_listener",
                crate::net::Kind::TcpStream => "zeo_tcp_stream",
                crate::net::Kind::UdpSocket => "zeo_udp_socket",
            };
            self.line(&format!("typedef {c_name} {name};"));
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
        if let Shape::SmallCString(capacity) = definition.shape {
            self.line(&format!(
                "typedef struct {{ uint8_t *heap; uintptr_t length; uint8_t stack[{capacity}]; }} {name};"
            ));
            return;
        }
        if let Shape::Object { kind, element } = definition.shape {
            self.object_definition(&name, kind, element);
            return;
        }
        if let Shape::Map { key, value } = definition.shape {
            let slot_name = format!("{name}_slot");
            self.line(&format!(
                "typedef struct {{ uint8_t state; {} key; {} value; }} {slot_name};",
                c_type(key),
                c_type(value)
            ));
            self.line(&format!(
                "typedef struct {{ {slot_name} *slots; uintptr_t capacity; uintptr_t length; uintptr_t tombstones; }} {name};"
            ));
            return;
        }
        if let Shape::Memory(kind) = definition.shape {
            self.line(&format!("typedef {} {name};", memory_storage(kind)));
            return;
        }
        if let Shape::RawPtr(element) = definition.shape {
            self.line(&format!("typedef {} *{name};", c_type(element)));
            return;
        }
        if let Shape::Slice { element, mutable } = definition.shape {
            let elem_c = c_type(element);
            let qual = if mutable { "" } else { "const " };
            self.line(&format!(
                "typedef struct {{ {qual}{elem_c} *data; uintptr_t length; }} {name};"
            ));
            self.line(&format!(
                "static inline {qual}{elem_c} *{name}_empty(void) {{ static _Alignas(_Alignof({elem_c})) uint8_t sentinel[1]; return ({qual}{elem_c} *)(void *)sentinel; }}"
            ));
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
        if definition.representation.is_some_and(|r| r.transparent)
            && let Shape::Record { fields, .. } = &definition.shape
            && fields.len() == 1
        {
            self.line(&format!("typedef {} {name};", c_type(fields[0].ty)));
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
            | Shape::Slice { .. }
            | Shape::RawPtr(_)
            | Shape::Object { .. }
            | Shape::SmallCString(_)
            | Shape::Map { .. }
            | Shape::Callback { .. }
            | Shape::View(_)
            | Shape::OwnedView(_)
            | Shape::Closure(_)
            | Shape::Interior(_)
            | Shape::Sync(_)
            | Shape::HostOs(_)
            | Shape::Net(_)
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

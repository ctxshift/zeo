//! Optional C++ declaration inspection. No libclang is loaded for C-only builds.

mod build;
mod inspect;
mod render_cxx;
mod render_zeo;
mod select;
#[cfg(test)]
mod tests;
mod value_abi;

use crate::syntax::CppSignature;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[cfg(test)]
pub(crate) use build::parse_depfile;
pub use build::{compile_adapter_group, compile_source, compiler_identity, resolve_header};
pub(crate) use inspect::{Requests, clear_memory_cache, inspect_import};
pub use inspect::{Usage, inspect, inspect_cached, inspect_inferred, inspect_inferred_cached};
pub use render_cxx::{adapter, adapter_unit};
pub use render_zeo::{render_class, render_field, render_function, render_value_struct};
pub(crate) use render_zeo::{render_exception_types, render_string};
pub use value_abi::{declaration_types, default_type_name};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ValueType {
    Void,
    Bool,
    USize,
    ISize,
    Signed(u8),
    Unsigned(u8),
    Float(u8),
    Text,
    Pointer {
        cpp_type: String,
        is_ref: bool,
        is_const: bool,
    },
    Enum {
        cpp_type: String,
        underlying_signed: bool,
        underlying_bits: u8,
    },
    ValueStruct {
        definition: Box<ValueStructDef>,
        by_const_ref: bool,
    },
    ClassHandle {
        cpp_type: String,
        zeo_name: String,
        mode: HandleMode,
    },
    StringView {
        by_const_ref: bool,
    },
    String(RecordUse),
    // Resolved after every class selection has established its ownership mode.
    Record {
        cpp_type: String,
        key: String,
        use_kind: RecordUse,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecordUse {
    Value,
    ConstRef,
    MutRef,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HandleMode {
    ConstRefParam,
    MutRefParam,
    NonOwningRefReturn,
    OwnedValueReturn,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValueStructDef {
    pub cpp_type: String,
    pub key: String,
    pub zeo_name: String,
    pub fields: Vec<Field>,
    pub location: Location,
}

impl ValueType {
    fn enum_integer(&self) -> Option<Self> {
        if let Self::Enum {
            underlying_signed,
            underlying_bits,
            ..
        } = self
        {
            Some(if *underlying_signed {
                Self::Signed(*underlying_bits)
            } else {
                Self::Unsigned(*underlying_bits)
            })
        } else {
            None
        }
    }
}

pub fn zeo_type(value: &ValueType) -> Result<&str, String> {
    if let Some(integer) = value.enum_integer() {
        return zeo_scalar(&integer);
    }
    match value {
        ValueType::Pointer { .. } => Ok("RawPointer"),
        ValueType::ValueStruct { definition, .. } => Ok(&definition.zeo_name),
        ValueType::ClassHandle { zeo_name, .. } => Ok(zeo_name),
        ValueType::StringView { .. } => Ok("CppStringView"),
        ValueType::String(_) => Ok("CppString"),
        _ => zeo_scalar(value),
    }
}

fn zeo_scalar(value: &ValueType) -> Result<&'static str, String> {
    match value {
        ValueType::Void => Ok("void"),
        ValueType::Bool => Ok("bool"),
        ValueType::USize => Ok("usize"),
        ValueType::ISize => Ok("isize"),
        ValueType::Signed(8) => Ok("i8"),
        ValueType::Signed(16) => Ok("i16"),
        ValueType::Signed(32) => Ok("i32"),
        ValueType::Signed(64) => Ok("i64"),
        ValueType::Unsigned(8) => Ok("u8"),
        ValueType::Unsigned(16) => Ok("u16"),
        ValueType::Unsigned(32) => Ok("u32"),
        ValueType::Unsigned(64) => Ok("u64"),
        ValueType::Float(32) => Ok("f32"),
        ValueType::Float(64) => Ok("f64"),
        ValueType::Text => Ok("Text"),
        _ => Err(format!("unsupported C++ scalar width: {value:?}")),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectionRequest {
    pub name: String,
    pub alias: Option<String>,
    pub macro_constant: bool,
    pub value_struct: bool,
    pub signature: Option<CppSignature>,
    pub members: Option<Vec<MemberRequest>>,
}

impl From<&str> for SelectionRequest {
    fn from(name: &str) -> Self {
        Self {
            name: name.into(),
            alias: None,
            macro_constant: false,
            value_struct: false,
            signature: None,
            members: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberRequest {
    pub name: String,
    pub alias: Option<String>,
    pub signature: Option<CppSignature>,
}

impl MemberRequest {
    pub(super) fn display_name(&self) -> String {
        selection_display(&self.name, self.signature.as_ref(), self.alias.as_deref())
    }
}

pub(crate) fn selection_display(
    name: &str,
    signature: Option<&CppSignature>,
    alias: Option<&str>,
) -> String {
    let Some(signature) = signature else {
        return name.to_owned();
    };
    match alias {
        Some(alias) => format!("{name}{signature} as {alias}"),
        None => format!("{name}{signature}"),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Overload {
    pub declaration: String,
    pub canonical_params: Vec<String>,
    pub return_type: String,
    #[serde(default)]
    pub lvalue_ref: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Function {
    pub name: String,
    pub zeo_alias: Option<String>,
    pub result: ValueType,
    pub parameters: Vec<ValueType>,
    pub parameter_names: Vec<String>,
    pub static_method: bool,
    pub const_method: bool,
    pub may_throw: bool,
    pub overload: Option<Overload>,
    #[serde(default)]
    pub usr: Option<String>,
    pub location: Location,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum SelectionIdentity {
    DefaultConstructor(String),
    Declaration {
        name: String,
        usr: String,
        arity: usize,
        const_method: bool,
    },
    Location {
        name: String,
        path: PathBuf,
        line: u32,
        column: u32,
        arity: usize,
        const_method: bool,
    },
}

impl Function {
    pub(super) fn selection_identity(&self) -> SelectionIdentity {
        if self.name.ends_with("::new") && self.parameters.is_empty() {
            return SelectionIdentity::DefaultConstructor(self.name.clone());
        }
        if let Some(usr) = self
            .overload
            .as_ref()
            .map(|overload| overload.declaration.as_str())
            .or(self.usr.as_deref())
        {
            return SelectionIdentity::Declaration {
                name: self.name.clone(),
                usr: usr.to_owned(),
                arity: self.parameters.len(),
                const_method: self.const_method,
            };
        }
        SelectionIdentity::Location {
            name: self.name.clone(),
            path: self.location.path.clone(),
            line: self.location.line,
            column: self.location.column,
            arity: self.parameters.len(),
            const_method: self.const_method,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Class {
    pub name: String,
    pub type_key: String,
    pub constructors: Vec<Function>,
    pub methods: Vec<Function>,
    pub fields: Vec<(Field, Option<String>)>,
    pub constants: Vec<(MemberRequest, Constant)>,
    pub unavailable_methods: BTreeMap<String, String>,
    #[serde(skip)]
    pub(super) lazy_members: BTreeSet<String>,
    pub implicit_default_ctor: bool,
    pub owned: bool,
    pub destructor: bool,
    #[serde(default)]
    pub destructor_location: Option<Location>,
    pub location: Location,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Constant {
    pub ty: ValueType,
    pub value: String,
    pub location: Location,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    pub class: String,
    pub name: String,
    pub ty: ValueType,
    pub readonly: bool,
    pub location: Location,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Location {
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Declaration {
    Functions(Vec<Function>),
    Class(Class),
    Constant(Constant),
    Field(Field),
    ValueStruct(ValueStructDef),
}

pub struct CachedDeclarations {
    pub declarations: Vec<Declaration>,
    pub names: Vec<String>,
    pub identity: String,
    pub(crate) exception_origins: BTreeMap<String, Location>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExceptionMessage {
    #[default]
    Omit,
    Capture,
}

// A bounded, allocation-free snapshot. The same capacity is used in both ABIs.
const EXCEPTION_MESSAGE_CAPACITY: usize = 256;

#[derive(Clone, Debug, Default)]
pub struct ExceptionPolicy {
    pub mappings: Vec<ExceptionMapping>,
    pub message: ExceptionMessage,
}

#[derive(Clone, Debug)]
pub struct ExceptionMapping {
    pub cpp_type: String,
    pub variant: String,
}

pub(crate) struct ExceptionHandler<'a> {
    variant: &'a str,
    cpp_type: Option<&'a str>,
    code: usize,
}

const ALLOCATION_FAILURE: ExceptionHandler<'static> = ExceptionHandler {
    variant: "AllocationFailure",
    cpp_type: Some("std::bad_alloc"),
    code: 1,
};
const STANDARD_EXCEPTION: ExceptionHandler<'static> = ExceptionHandler {
    variant: "StandardException",
    cpp_type: Some("std::exception"),
    code: 2,
};
const UNKNOWN_EXCEPTION: ExceptionHandler<'static> = ExceptionHandler {
    variant: "UnknownException",
    cpp_type: None,
    code: 3,
};

impl ExceptionHandler<'_> {
    fn is_mapped(&self) -> bool {
        self.code > UNKNOWN_EXCEPTION.code
    }
}

impl ExceptionPolicy {
    pub(crate) fn handlers(&self) -> impl Iterator<Item = ExceptionHandler<'_>> {
        std::iter::once(ALLOCATION_FAILURE)
            .chain(
                self.mappings
                    .iter()
                    .enumerate()
                    .map(|(index, mapping)| ExceptionHandler {
                        variant: &mapping.variant,
                        cpp_type: Some(&mapping.cpp_type),
                        code: UNKNOWN_EXCEPTION.code + 1 + index,
                    }),
            )
            .chain([STANDARD_EXCEPTION, UNKNOWN_EXCEPTION])
    }

    fn captures_message(&self, handler: &ExceptionHandler<'_>) -> bool {
        self.message == ExceptionMessage::Capture && handler.cpp_type.is_some()
    }

    pub(crate) fn reserved_variant(name: &str) -> bool {
        [ALLOCATION_FAILURE, STANDARD_EXCEPTION, UNKNOWN_EXCEPTION]
            .iter()
            .any(|handler| handler.variant == name)
    }
}

#[derive(Clone)]
pub struct Binding {
    pub header: PathBuf,
    pub cxx_name: String,
    pub link_name: String,
    pub function: Function,
    pub include_dirs: Vec<PathBuf>,
    pub standard: String,
    pub defines: BTreeMap<String, String>,
    pub operation: Option<ClassOperation>,
    pub import_digest: String,
    pub exceptions: ExceptionPolicy,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct AdapterGroupKey {
    pub header: PathBuf,
    pub standard: String,
    pub include_dirs: Vec<PathBuf>,
    pub defines: BTreeMap<String, String>,
}

pub struct AdapterGroup<'a> {
    pub key: AdapterGroupKey,
    pub bindings: Vec<&'a Binding>,
    pub import_digests: Vec<String>,
}

pub(crate) fn canonical_key(path: &Path) -> Result<PathBuf, String> {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    crate::project::lexical_key(&resolved).map_err(|err| err.to_string())
}

/// Collect adapters with the same compiler inputs into one translation unit.
///
/// A native link name can only be defined in one group within a build.
pub fn group_adapters(bindings: &[Binding]) -> Result<Vec<AdapterGroup<'_>>, String> {
    let mut groups = BTreeMap::new();
    for binding in bindings {
        let key = AdapterGroupKey {
            header: canonical_key(&binding.header)?,
            standard: binding.standard.clone(),
            include_dirs: binding
                .include_dirs
                .iter()
                .map(|path| canonical_key(path))
                .collect::<Result<_, _>>()?,
            defines: binding.defines.clone(),
        };
        let (symbols, digests) = groups
            .entry(key)
            .or_insert_with(|| (BTreeMap::new(), BTreeSet::new()));
        symbols.entry(binding.link_name.as_str()).or_insert(binding);
        digests.insert(binding.import_digest.as_str());
    }

    let mut linked_symbols = BTreeSet::new();
    groups
        .into_iter()
        .map(|(key, (symbols, digests))| {
            for symbol in symbols.keys() {
                if !linked_symbols.insert(*symbol) {
                    return Err(format!(
                        "{}: C++ adapter symbol '{symbol}' is imported with different compiler settings",
                        key.header.display()
                    ));
                }
            }
            Ok(AdapterGroup {
                key,
                bindings: symbols.into_values().collect(),
                import_digests: digests.into_iter().map(str::to_owned).collect(),
            })
        })
        .collect()
}

#[derive(Clone)]
pub enum ClassOperation {
    Constructor(String),
    Method { class: String, name: String },
    Release(String),
    FieldGet { class: String, name: String },
    FieldSet { class: String, name: String },
}

pub struct ClassContext<'a> {
    pub header: &'a Path,
    pub cxx_name: &'a str,
    pub zeo_name: &'a str,
    pub include_dirs: Vec<PathBuf>,
    pub standard: &'a str,
    pub defines: BTreeMap<String, String>,
    pub import_digest: &'a str,
    pub exceptions: &'a ExceptionPolicy,
}

pub struct ClassRendered {
    pub source: String,
    pub symbols: BTreeMap<String, String>,
    pub unsafe_wrappers: BTreeSet<String>,
    pub bindings: Vec<Binding>,
    pub exports: Vec<ClassExport>,
    pub needs_error: bool,
}

pub struct ClassExport {
    pub name: String,
    pub member: Option<(String, Option<String>)>,
    pub location: Location,
}

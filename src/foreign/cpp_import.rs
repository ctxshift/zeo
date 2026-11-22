//! Optional C++ declaration inspection. No libclang is loaded for C-only builds.

mod build;
mod inspect;
mod render_cxx;
mod render_zeo;
mod select;
#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[cfg(test)]
pub(crate) use build::parse_depfile;
pub use build::{compile_adapter, compile_source, compiler_identity, resolve_header};
pub use inspect::{inspect, inspect_cached, inspect_inferred, inspect_inferred_cached};
pub use render_cxx::adapter;
pub use render_zeo::{render_class, render_field, zeo_parameter_names};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ValueType {
    Void,
    Bool,
    Signed(u8),
    Unsigned(u8),
    Float(u8),
    Text,
}

pub fn zeo_type(value: &ValueType) -> Result<&'static str, String> {
    match value {
        ValueType::Void => Ok("void"),
        ValueType::Bool => Ok("bool"),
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
pub struct Function {
    pub name: String,
    pub result: ValueType,
    pub parameters: Vec<ValueType>,
    pub parameter_names: Vec<String>,
    pub static_method: bool,
    pub const_method: bool,
    pub may_throw: bool,
    pub location: Location,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Class {
    pub name: String,
    pub constructors: Vec<Function>,
    pub methods: Vec<Function>,
    pub destructor: bool,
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
}

pub struct CachedDeclarations {
    pub declarations: Vec<Declaration>,
    pub names: Vec<String>,
    pub identity: String,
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
}

pub struct ClassRendered {
    pub source: String,
    pub symbols: BTreeMap<String, String>,
    pub unsafe_wrappers: BTreeSet<String>,
    pub bindings: Vec<Binding>,
    pub needs_error: bool,
}

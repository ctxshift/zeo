//! Optional C++ declaration inspection. No libclang is loaded for C-only builds.

use clang::{
    Accessibility, Clang, Entity, EntityKind, EvaluationResult, ExceptionSpecification, Index,
    TemplateArgument, Type, TypeKind, Unsaved,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

static CLANG_LOCK: Mutex<()> = Mutex::new(());
static IMPORT_CACHE_LOCK: Mutex<()> = Mutex::new(());
static CLANG_LOAD_FAILURE: OnceLock<String> = OnceLock::new();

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

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CachedInspection {
    schema: u32,
    digest: String,
    payload: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InspectionPayload {
    dependencies: BTreeMap<PathBuf, String>,
    importer: PathBuf,
    importer_digest: String,
    declarations: Vec<Declaration>,
    #[serde(default)]
    names: Vec<String>,
}

pub struct CachedDeclarations {
    pub declarations: Vec<Declaration>,
    pub names: Vec<String>,
    pub identity: String,
}

type Inspection = (Vec<Declaration>, Vec<String>, BTreeSet<PathBuf>, PathBuf);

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

pub fn render_class(class: &Class, context: &ClassContext<'_>) -> Result<ClassRendered, String> {
    if class.constructors.len() > 1 {
        return Err(format!(
            "C++ class '{}' has multiple constructors; select an overload explicitly",
            context.cxx_name
        ));
    }
    let name = context.zeo_name;
    let mut source = format!("use std;\npub resource struct {name} {{ raw: RawPointer }}\n");
    let mut symbols = BTreeMap::new();
    let mut unsafe_wrappers = BTreeSet::new();
    let mut bindings = Vec::new();
    let mut make_binding = |function: Function, operation: ClassOperation, tag: &str| {
        let symbol = format!(
            "zcpp_{}",
            &crate::fingerprint::bytes(
                format!("{}\0{}\0{tag}", context.header.display(), context.cxx_name).as_bytes()
            )[..24]
        );
        let binding = Binding {
            header: context.header.to_owned(),
            cxx_name: context.cxx_name.to_owned(),
            link_name: symbol.clone(),
            function,
            include_dirs: context.include_dirs.clone(),
            standard: context.standard.to_owned(),
            defines: context.defines.clone(),
            operation: Some(operation),
            import_digest: context.import_digest.to_owned(),
        };
        bindings.push(binding);
        symbol
    };
    let constructor = class
        .constructors
        .first()
        .cloned()
        .unwrap_or_else(|| Function {
            name: format!("{}::{}", context.cxx_name, class.name),
            result: ValueType::Void,
            parameters: Vec::new(),
            parameter_names: Vec::new(),
            static_method: false,
            const_method: false,
            may_throw: true,
            location: class.location.clone(),
        });
    let names = zeo_parameter_names(&constructor, false);
    let parameters = zeo_parameters(&constructor.parameters, &names)?;
    let ctor = format!("{name}_new");
    let symbol = make_binding(
        constructor,
        ClassOperation::Constructor(context.cxx_name.to_owned()),
        "new",
    );
    let raw = format!("raw_{}", symbol.trim_start_matches("zcpp_"));
    let outcome = format!("CppOutcome_{}", symbol.trim_start_matches("zcpp_"));
    source.push_str(&format!("repr(C) struct {outcome} {{ pub error: i32, pub value: RawPointer }}\nextern C fn {raw}({}) -> {outcome};\n", parameters.join(", ")));
    let arguments = names.join(", ");
    source.push_str(&format!("pub fn {ctor}({}) -> Result<{name}, CppError> {{ unsafe {{ const outcome = {raw}({arguments}); if outcome.error == 0 {{ return Result.Ok(new {name} {{ raw: outcome.value }}); }} if outcome.error == 1 {{ return Result.Err(CppError.AllocationFailure); }} if outcome.error == 2 {{ return Result.Err(CppError.StandardException); }} return Result.Err(CppError.UnknownException); }} }}\n", parameters.join(", ")));
    symbols.insert(raw, symbol);
    unsafe_wrappers.insert(ctor);
    let mut seen = BTreeSet::new();
    for method in &class.methods {
        if !seen.insert(&method.name) {
            return Err(format!(
                "C++ method '{}' is overloaded; select an overload explicitly",
                method.name
            ));
        }
        let method_name = method.name.rsplit("::").next().unwrap_or(&method.name);
        let zeo_name = format!("{name}_{method_name}");
        let mut zeo_params = if method.static_method {
            Vec::new()
        } else if method.const_method {
            vec![format!("self: &{name}")]
        } else {
            vec![format!("self: &mut {name}")]
        };
        let names = zeo_parameter_names(method, !method.static_method);
        zeo_params.extend(zeo_parameters(&method.parameters, &names)?);
        let symbol = make_binding(
            method.clone(),
            ClassOperation::Method {
                class: context.cxx_name.to_owned(),
                name: method_name.to_owned(),
            },
            &format!("method:{method_name}"),
        );
        let suffix = symbol.trim_start_matches("zcpp_");
        let raw = format!("raw_{suffix}");
        let result = zeo_type(&method.result)?;
        let mut raw_params = if method.static_method {
            Vec::new()
        } else {
            vec!["self: RawPointer".to_owned()]
        };
        let raw_names = (0..method.parameters.len())
            .map(|i| format!("p{i}"))
            .collect::<Vec<_>>();
        raw_params.extend(zeo_parameters(&method.parameters, &raw_names)?);
        let arguments = names.join(", ");
        let arguments = if method.static_method {
            arguments
        } else if arguments.is_empty() {
            "(*self).raw".to_owned()
        } else {
            format!("(*self).raw, {arguments}")
        };
        if method.may_throw {
            let outcome = format!("CppOutcome_{suffix}");
            let field = if result == "void" {
                String::new()
            } else {
                format!(", pub value: {result}")
            };
            source.push_str(&format!("repr(C) struct {outcome} {{ pub error: i32{field} }}\nextern C fn {raw}({}) -> {outcome};\n", raw_params.join(", ")));
            let success = if result == "void" {
                "Result.Ok".to_owned()
            } else {
                "Result.Ok(outcome.value)".to_owned()
            };
            source.push_str(&format!("pub fn {zeo_name}({}) -> Result<{result}, CppError> {{ unsafe {{ const outcome = {raw}({arguments}); if outcome.error == 0 {{ return {success}; }} if outcome.error == 1 {{ return Result.Err(CppError.AllocationFailure); }} if outcome.error == 2 {{ return Result.Err(CppError.StandardException); }} return Result.Err(CppError.UnknownException); }} }}\n", zeo_params.join(", ")));
        } else {
            source.push_str(&format!("extern C fn {raw}({}) -> {result};\npub fn {zeo_name}({}) -> {result} {{ unsafe {{ return {raw}({arguments}); }} }}\n", raw_params.join(", "), zeo_params.join(", ")));
        }
        symbols.insert(raw, symbol);
        unsafe_wrappers.insert(zeo_name);
    }
    let release = format!("{name}_release");
    let function = Function {
        name: release.clone(),
        result: ValueType::Void,
        parameters: Vec::new(),
        parameter_names: Vec::new(),
        static_method: false,
        const_method: false,
        may_throw: false,
        location: class.location.clone(),
    };
    let symbol = make_binding(
        function,
        ClassOperation::Release(context.cxx_name.to_owned()),
        "release",
    );
    let raw = format!("raw_{}", symbol.trim_start_matches("zcpp_"));
    source.push_str(&format!("extern C fn {raw}(self: RawPointer) -> void;\npub fn {release}(self: {name}) -> void {{ unsafe {{ const raw = self.raw; std.ownership.assume_released(move self); {raw}(raw); }} }}\n"));
    symbols.insert(raw, symbol);
    unsafe_wrappers.insert(release);
    Ok(ClassRendered {
        source,
        symbols,
        unsafe_wrappers,
        bindings,
        needs_error: true,
    })
}

pub fn render_field(
    field: &Field,
    context: &ClassContext<'_>,
    name: &str,
) -> Result<ClassRendered, String> {
    let ty = zeo_type(&field.ty)?;
    let mut source = String::new();
    let mut symbols = BTreeMap::new();
    let mut unsafe_wrappers = BTreeSet::new();
    let mut bindings = Vec::new();
    for setter in [false, true] {
        if setter && field.readonly {
            continue;
        }
        let tag = if setter { "set" } else { "get" };
        let symbol = format!(
            "zcpp_{}",
            &crate::fingerprint::bytes(
                format!(
                    "{}\0{}\0{}\0{tag}",
                    context.header.display(),
                    field.class,
                    field.name
                )
                .as_bytes()
            )[..24]
        );
        let raw = format!("raw_{}", symbol.trim_start_matches("zcpp_"));
        let zeo_name = if setter {
            format!("{}_set_{name}", context.zeo_name)
        } else {
            format!("{}_{name}", context.zeo_name)
        };
        let function = Function {
            name: zeo_name.clone(),
            result: if setter {
                ValueType::Void
            } else {
                field.ty.clone()
            },
            parameters: if setter {
                vec![field.ty.clone()]
            } else {
                Vec::new()
            },
            parameter_names: if setter {
                vec!["value".into()]
            } else {
                Vec::new()
            },
            static_method: false,
            const_method: !setter,
            may_throw: false,
            location: field.location.clone(),
        };
        if setter {
            source.push_str(&format!("extern C fn {raw}(self: RawPointer, value: {ty}) -> void;\npub fn {zeo_name}(self: &mut {}, value: {ty}) -> void {{ unsafe {{ {raw}((*self).raw, value); }} }}\n", context.zeo_name));
        } else {
            source.push_str(&format!("extern C fn {raw}(self: RawPointer) -> {ty};\npub fn {zeo_name}(self: &{}) -> {ty} {{ unsafe {{ return {raw}((*self).raw); }} }}\n", context.zeo_name));
        }
        symbols.insert(raw, symbol.clone());
        unsafe_wrappers.insert(zeo_name);
        bindings.push(Binding {
            header: context.header.to_owned(),
            cxx_name: format!("{}::{}", field.class, field.name),
            link_name: symbol,
            function,
            include_dirs: context.include_dirs.clone(),
            standard: context.standard.to_owned(),
            defines: context.defines.clone(),
            operation: Some(if setter {
                ClassOperation::FieldSet {
                    class: field.class.clone(),
                    name: field.name.clone(),
                }
            } else {
                ClassOperation::FieldGet {
                    class: field.class.clone(),
                    name: field.name.clone(),
                }
            }),
            import_digest: context.import_digest.to_owned(),
        });
    }
    Ok(ClassRendered {
        source,
        symbols,
        unsafe_wrappers,
        bindings,
        needs_error: false,
    })
}

fn zeo_parameters(parameters: &[ValueType], names: &[String]) -> Result<Vec<String>, String> {
    parameters
        .iter()
        .zip(names)
        .map(|(ty, name)| zeo_type(ty).map(|ty| format!("{name}: {ty}")))
        .collect()
}

pub fn zeo_parameter_names(function: &Function, has_self: bool) -> Vec<String> {
    let mut used = BTreeSet::from(["outcome".to_owned()]);
    if has_self {
        used.insert("self".to_owned());
    }
    let mut names = function
        .parameter_names
        .iter()
        .take(function.parameters.len())
        .map(|name| {
            if crate::syntax::is_identifier(name) && used.insert(name.clone()) {
                name.clone()
            } else {
                String::new()
            }
        })
        .collect::<Vec<_>>();
    names.resize(function.parameters.len(), String::new());
    for (index, name) in names.iter_mut().enumerate() {
        if name.is_empty() {
            let mut fallback = format!("p{index}");
            while !used.insert(fallback.clone()) {
                fallback.push('_');
            }
            *name = fallback;
        }
    }
    names
}

pub fn adapter(binding: &Binding) -> Result<String, String> {
    if let Some(operation) = &binding.operation {
        return class_adapter(binding, operation);
    }
    let result = cpp_type(&binding.function.result)?;
    let parameters = binding
        .function
        .parameters
        .iter()
        .enumerate()
        .map(|(index, ty)| cpp_type(ty).map(|ty| format!("{ty} p{index}")))
        .collect::<Result<Vec<_>, _>>()?;
    let arguments = (0..binding.function.parameters.len())
        .map(|index| format!("p{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let header = crate::analysis::lexical_key(&binding.header)
        .map_err(|error| error.to_string())?
        .display()
        .to_string()
        .replace('\\', "/");
    if header.contains('"') {
        return Err("C++ header path cannot contain a quote".into());
    }
    let call = format!("{}({arguments})", binding.cxx_name);
    let body = if result == "void" {
        format!("{call};")
    } else {
        format!("return {call};")
    };
    if binding.function.may_throw {
        let outcome = format!("zcpp_outcome_{}", binding.link_name);
        let value_field = if result == "void" {
            String::new()
        } else {
            format!(" {result} value;")
        };
        let success = if result == "void" {
            format!("{call}; return {{0}};")
        } else {
            format!("return {{0, {call}}};")
        };
        let failure = |code| {
            if result == "void" {
                format!("return {{{code}}};")
            } else {
                format!("return {{{code}, {{}}}};")
            }
        };
        return Ok(format!(
            "#include <cstdint>\n#include <exception>\n#include <new>\n#include \"{header}\"\nstruct {outcome} {{ int32_t error;{value_field} }};\nextern \"C\" {outcome} {}({}) noexcept {{ try {{ {success} }} catch (const std::bad_alloc&) {{ {} }} catch (const std::exception&) {{ {} }} catch (...) {{ {} }} }}\n",
            binding.link_name,
            parameters.join(", "),
            failure(1),
            failure(2),
            failure(3)
        ));
    }
    Ok(format!(
        "#include <cstdint>\n#include \"{header}\"\nextern \"C\" {result} {}({}) noexcept {{ {body} }}\n",
        binding.link_name,
        parameters.join(", ")
    ))
}

fn class_adapter(binding: &Binding, operation: &ClassOperation) -> Result<String, String> {
    let header = crate::analysis::lexical_key(&binding.header)
        .map_err(|error| error.to_string())?
        .display()
        .to_string()
        .replace('\\', "/");
    if header.contains('"') {
        return Err("C++ header path cannot contain a quote".into());
    }
    let parameters = binding
        .function
        .parameters
        .iter()
        .enumerate()
        .map(|(index, ty)| cpp_type(ty).map(|ty| format!("{ty} p{index}")))
        .collect::<Result<Vec<_>, _>>()?;
    let arguments = (0..parameters.len())
        .map(|index| format!("p{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let prelude = format!(
        "#include <cstdint>\n#include <exception>\n#include <new>\n#include <type_traits>\n#include \"{header}\"\n"
    );
    let symbol = &binding.link_name;
    match operation {
        ClassOperation::Constructor(class) => {
            let outcome = format!("zcpp_outcome_{symbol}");
            Ok(format!(
                "{prelude}struct {outcome} {{ int32_t error; void* value; }};\nextern \"C\" {outcome} {symbol}({}) noexcept {{ try {{ return {{0, new {class}({arguments})}}; }} catch (const std::bad_alloc&) {{ return {{1, nullptr}}; }} catch (const std::exception&) {{ return {{2, nullptr}}; }} catch (...) {{ return {{3, nullptr}}; }} }}\n",
                parameters.join(", ")
            ))
        }
        ClassOperation::Method { class, name } => {
            let result = cpp_type(&binding.function.result)?;
            let receiver = if binding.function.const_method {
                format!("const {class}*")
            } else {
                format!("{class}*")
            };
            let parameters = if binding.function.static_method {
                parameters.join(", ")
            } else {
                std::iter::once("void* self".to_owned())
                    .chain(parameters)
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let call = if binding.function.static_method {
                format!("{class}::{name}({arguments})")
            } else {
                format!("static_cast<{receiver}>(self)->{name}({arguments})")
            };
            if binding.function.may_throw {
                let outcome = format!("zcpp_outcome_{symbol}");
                let value_field = if result == "void" {
                    String::new()
                } else {
                    format!(" {result} value;")
                };
                let success = if result == "void" {
                    format!("{call}; return {{0}};")
                } else {
                    format!("return {{0, {call}}};")
                };
                let failure = |code| {
                    if result == "void" {
                        format!("return {{{code}}};")
                    } else {
                        format!("return {{{code}, {{}}}};")
                    }
                };
                Ok(format!(
                    "{prelude}struct {outcome} {{ int32_t error;{value_field} }};\nextern \"C\" {outcome} {symbol}({parameters}) noexcept {{ try {{ {success} }} catch (const std::bad_alloc&) {{ {} }} catch (const std::exception&) {{ {} }} catch (...) {{ {} }} }}\n",
                    failure(1),
                    failure(2),
                    failure(3)
                ))
            } else {
                let body = if result == "void" {
                    format!("{call};")
                } else {
                    format!("return {call};")
                };
                Ok(format!(
                    "{prelude}extern \"C\" {result} {symbol}({parameters}) noexcept {{ {body} }}\n"
                ))
            }
        }
        ClassOperation::Release(class) => Ok(format!(
            "{prelude}static_assert(std::is_nothrow_destructible_v<{class}>);\nextern \"C\" void {symbol}(void* self) noexcept {{ delete static_cast<{class}*>(self); }}\n"
        )),
        ClassOperation::FieldGet { class, name } => {
            let ty = cpp_type(&binding.function.result)?;
            Ok(format!(
                "{prelude}extern \"C\" {ty} {symbol}(void* self) noexcept {{ return static_cast<const {class}*>(self)->{name}; }}\n"
            ))
        }
        ClassOperation::FieldSet { class, name } => {
            let ty = cpp_type(&binding.function.parameters[0])?;
            Ok(format!(
                "{prelude}extern \"C\" void {symbol}(void* self, {ty} value) noexcept {{ static_cast<{class}*>(self)->{name} = value; }}\n"
            ))
        }
    }
}

fn cpp_type(value: &ValueType) -> Result<&'static str, String> {
    match value {
        ValueType::Void => Ok("void"),
        ValueType::Bool => Ok("bool"),
        ValueType::Signed(8) => Ok("int8_t"),
        ValueType::Signed(16) => Ok("int16_t"),
        ValueType::Signed(32) => Ok("int32_t"),
        ValueType::Signed(64) => Ok("int64_t"),
        ValueType::Unsigned(8) => Ok("uint8_t"),
        ValueType::Unsigned(16) => Ok("uint16_t"),
        ValueType::Unsigned(32) => Ok("uint32_t"),
        ValueType::Unsigned(64) => Ok("uint64_t"),
        ValueType::Float(32) => Ok("float"),
        ValueType::Float(64) => Ok("double"),
        _ => Err(format!("unsupported C++ scalar width: {value:?}")),
    }
}

pub fn compile_adapter(
    source: &Path,
    object: &Path,
    binding: &Binding,
    optimized: bool,
) -> Result<(), String> {
    compile_source(
        source,
        object,
        &binding.standard,
        &binding.include_dirs,
        &binding.defines,
        optimized,
    )
    .map(|_| ())
    .map_err(|error| format!("{}: {error}", binding.header.display()))
}

pub fn compiler_identity() -> Result<String, String> {
    #[cfg(windows)]
    let environment = crate::toolchain_env::msvc()?;
    let compiler = std::env::var_os("CXX").unwrap_or_else(|| {
        #[cfg(windows)]
        {
            environment.compiler.clone().into_os_string()
        }
        #[cfg(not(windows))]
        {
            "c++".into()
        }
    });
    let path = PathBuf::from(&compiler);
    let resolved = if path.is_file() {
        std::path::absolute(&path).map_err(|error| error.to_string())?
    } else {
        #[cfg(windows)]
        let search = environment.value("PATH").unwrap_or_default();
        #[cfg(not(windows))]
        let search = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&search)
            .flat_map(|directory| {
                #[cfg(windows)]
                {
                    vec![
                        directory.join(&compiler),
                        directory.join(format!("{}.exe", path.display())),
                    ]
                }
                #[cfg(not(windows))]
                {
                    vec![directory.join(&compiler)]
                }
            })
            .find(|candidate| candidate.is_file())
            .ok_or_else(|| format!("C++ compiler '{}' was not found", path.display()))?
    };
    let compiler_digest = crate::fingerprint::file(&resolved).map_err(|error| error.to_string())?;
    #[cfg(windows)]
    let environment_digest = crate::fingerprint::bytes(
        &serde_json::to_vec(&environment).map_err(|error| error.to_string())?,
    );
    #[cfg(not(windows))]
    let environment_digest = crate::fingerprint::bytes(
        &serde_json::to_vec(&(
            std::env::var_os("CPATH").map(|value| value.to_string_lossy().into_owned()),
            std::env::var_os("CPLUS_INCLUDE_PATH")
                .map(|value| value.to_string_lossy().into_owned()),
            std::env::var_os("LIBRARY_PATH").map(|value| value.to_string_lossy().into_owned()),
        ))
        .map_err(|error| error.to_string())?,
    );
    Ok(crate::fingerprint::bytes(
        &serde_json::to_vec(&(
            resolved,
            compiler_digest,
            environment_digest,
            std::env::var_os("PATH").map(|value| value.to_string_lossy().into_owned()),
        ))
        .map_err(|error| error.to_string())?,
    ))
}

pub fn compile_source(
    source: &Path,
    object: &Path,
    standard: &str,
    include_dirs: &[PathBuf],
    defines: &BTreeMap<String, String>,
    optimized: bool,
) -> Result<Vec<PathBuf>, String> {
    let source = crate::analysis::lexical_key(source).map_err(|error| error.to_string())?;
    let include_dirs = include_dirs
        .iter()
        .map(|directory| crate::analysis::lexical_key(directory).map_err(|error| error.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    #[cfg(windows)]
    let environment = crate::toolchain_env::msvc()?;
    let compiler = std::env::var_os("CXX").unwrap_or_else(|| {
        #[cfg(windows)]
        {
            environment.compiler.clone().into_os_string()
        }
        #[cfg(not(windows))]
        {
            "c++".into()
        }
    });
    let mut command = std::process::Command::new(&compiler);
    let dependency = object.with_extension(if cfg!(windows) { "deps.json" } else { "deps.d" });
    #[cfg(windows)]
    {
        let stem = Path::new(&compiler)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        if !matches!(stem.as_str(), "cl" | "clang-cl") {
            return Err("Windows C++ imports require MSVC cl or clang-cl in CXX".into());
        }
        environment.apply(&mut command);
        let standard = match standard {
            "c++17" => "c++17",
            "c++20" => "c++20",
            "c++23" => "c++latest",
            other => return Err(format!("unsupported C++ standard '{other}'")),
        };
        command
            .args(["/nologo", "/TP", "/EHsc", "/c"])
            .arg("/sourceDependencies")
            .arg(&dependency)
            .arg(format!("/std:{standard}"))
            .arg(if optimized { "/O2" } else { "/Od" })
            .arg(format!("/Fo{}", object.display()));
        for directory in &include_dirs {
            command.arg(format!("/I{}", directory.display()));
        }
        for (name, value) in defines {
            command.arg(format!("/D{name}={value}"));
        }
        command.arg(&source);
    }
    #[cfg(not(windows))]
    {
        command
            .arg(format!("-std={standard}"))
            .arg("-MD")
            .arg("-MF")
            .arg(&dependency)
            .arg(if optimized { "-O2" } else { "-O0" })
            .args(["-fPIC", "-c"])
            .arg(&source)
            .arg("-o")
            .arg(object);
        for directory in &include_dirs {
            command.arg("-I").arg(directory);
        }
        for (name, value) in defines {
            command.arg(format!("-D{name}={value}"));
        }
    }
    let output = command.output().map_err(|error| {
        format!(
            "cannot run C++ compiler '{}': {error}",
            compiler.to_string_lossy()
        )
    })?;
    if !output.status.success() {
        return Err(format!(
            "C++ compilation failed for {}:\n{}{}",
            source.display(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let bytes = std::fs::read(&dependency)
        .map_err(|error| format!("C++ dependency output {}: {error}", dependency.display()))?;
    #[cfg(windows)]
    let dependencies = {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Report {
            data: Data,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Data {
            source: PathBuf,
            includes: Vec<PathBuf>,
        }
        let report: Report = serde_json::from_slice(&bytes)
            .map_err(|error| format!("invalid C++ dependency output: {error}"))?;
        if report
            .data
            .source
            .canonicalize()
            .map_err(|e| e.to_string())?
            != source.canonicalize().map_err(|e| e.to_string())?
        {
            return Err("C++ dependency output names a different source".into());
        }
        report.data.includes
    };
    #[cfg(not(windows))]
    let dependencies = parse_depfile(&bytes)?;
    Ok(dependencies)
}

#[cfg(not(windows))]
fn parse_depfile(bytes: &[u8]) -> Result<Vec<PathBuf>, String> {
    let text = std::str::from_utf8(bytes).map_err(|error| error.to_string())?;
    let (_, rest) = text
        .split_once(':')
        .ok_or("invalid C++ dependency output: missing target")?;
    let mut paths = Vec::new();
    let mut current = String::new();
    let mut chars = rest.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => match chars.next() {
                Some('\n') => {}
                Some('\r') => {
                    if chars.next() != Some('\n') {
                        return Err("invalid C++ dependency output: bad continuation".into());
                    }
                }
                Some(escaped) => current.push(escaped),
                None => return Err("invalid C++ dependency output: trailing escape".into()),
            },
            ' ' | '\t' | '\n' | '\r' if !current.is_empty() => {
                paths.push(PathBuf::from(std::mem::take(&mut current)));
            }
            ' ' | '\t' | '\n' | '\r' => {}
            _ => current.push(ch),
        }
    }
    if !current.is_empty() {
        paths.push(PathBuf::from(current));
    }
    if paths.is_empty() {
        return Err("invalid C++ dependency output: no files".into());
    }
    Ok(paths)
}

/// Resolves a quoted header first beside its Zeo source, then in declared
/// package include directories. Search order is part of the import contract.
pub fn resolve_header(
    package_root: &Path,
    source: &Path,
    header: &str,
    include_dirs: &[PathBuf],
) -> Result<PathBuf, String> {
    let relative = Path::new(header);
    if relative.as_os_str().is_empty()
        || relative.components().any(|component| {
            !matches!(
                component,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
    {
        return Err(format!("C++ header '{header}' must be a relative path"));
    }
    let candidates = std::iter::once(source.parent().unwrap_or(package_root).to_owned()).chain(
        include_dirs
            .iter()
            .map(|directory| package_root.join(directory)),
    );
    for directory in candidates {
        let path = directory.join(relative);
        if path.is_file() {
            return Ok(path);
        }
    }
    Err(format!(
        "C++ header '{header}' not found beside '{}' or in cpp.include-dirs",
        source.display()
    ))
}

/// Inspects selected, fully qualified declarations in a C++ header.
/// The caller owns include paths, macros and target arguments passed to Clang.
pub fn inspect(
    header: &Path,
    selections: &[String],
    arguments: &[String],
) -> Result<Vec<Declaration>, String> {
    inspect_dependencies(header, selections, arguments, false)
        .map(|(declarations, _, _, _)| declarations)
}

pub fn inspect_cached(
    header: &Path,
    selections: &[String],
    arguments: &[String],
    cache_root: &Path,
) -> Result<CachedDeclarations, String> {
    inspect_cached_inner(header, selections, arguments, cache_root, false)
}

pub fn inspect_inferred(
    header: &Path,
    usages: &[String],
    arguments: &[String],
) -> Result<CachedDeclarations, String> {
    let (declarations, names, _, _) = inspect_dependencies(header, usages, arguments, true)?;
    Ok(CachedDeclarations {
        declarations,
        names,
        identity: String::new(),
    })
}

pub fn inspect_inferred_cached(
    header: &Path,
    usages: &[String],
    arguments: &[String],
    cache_root: &Path,
) -> Result<CachedDeclarations, String> {
    inspect_cached_inner(header, usages, arguments, cache_root, true)
}

fn inspect_cached_inner(
    header: &Path,
    selections: &[String],
    arguments: &[String],
    cache_root: &Path,
    inferred: bool,
) -> Result<CachedDeclarations, String> {
    let _guard = IMPORT_CACHE_LOCK
        .lock()
        .map_err(|error| error.to_string())?;
    let key = crate::fingerprint::bytes(
        &serde_json::to_vec(&(
            header,
            selections,
            arguments,
            inferred,
            std::env::var_os("LIBCLANG_PATH").map(|path| path.to_string_lossy().into_owned()),
        ))
        .map_err(|error| error.to_string())?,
    );
    let path = cache_root.join(format!("{key}.json"));
    if let Ok(bytes) = std::fs::read(&path)
        && let Ok(cached) = serde_json::from_slice::<CachedInspection>(&bytes)
        && cached.schema == 5
        && crate::fingerprint::bytes(cached.payload.as_bytes()) == cached.digest
        && let Ok(payload) = serde_json::from_str::<InspectionPayload>(&cached.payload)
        && crate::fingerprint::file(&payload.importer).ok().as_deref()
            == Some(payload.importer_digest.as_str())
        && payload
            .dependencies
            .iter()
            .all(|(path, digest)| crate::fingerprint::file(path).ok().as_deref() == Some(digest))
    {
        crate::metrics::count("cpp_import_cache_hits", 1);
        return Ok(CachedDeclarations {
            declarations: payload.declarations,
            names: payload.names,
            identity: cached.digest,
        });
    }
    crate::metrics::count("cpp_import_cache_misses", 1);
    let (declarations, names, dependencies, importer) =
        inspect_dependencies(header, selections, arguments, inferred)?;
    let dependencies = dependencies
        .into_iter()
        .map(|path| {
            crate::fingerprint::file(&path)
                .map(|digest| (path, digest))
                .map_err(|error| error.to_string())
        })
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    let payload = serde_json::to_string(&InspectionPayload {
        dependencies,
        importer_digest: crate::fingerprint::file(&importer).map_err(|error| error.to_string())?,
        importer,
        declarations: declarations.clone(),
        names: names.clone(),
    })
    .map_err(|error| error.to_string())?;
    let saved = CachedInspection {
        schema: 5,
        digest: crate::fingerprint::bytes(payload.as_bytes()),
        payload,
    };
    crate::cache::publish(
        &path,
        &serde_json::to_vec(&saved).map_err(|error| error.to_string())?,
    )?;
    Ok(CachedDeclarations {
        declarations,
        names,
        identity: saved.digest,
    })
}

fn inspect_dependencies(
    header: &Path,
    selections: &[String],
    arguments: &[String],
    inferred: bool,
) -> Result<Inspection, String> {
    let _guard = CLANG_LOCK.lock().map_err(|error| error.to_string())?;
    if let Some(error) = CLANG_LOAD_FAILURE.get() {
        return Err(error.clone());
    }
    let clang = Clang::new().map_err(|error| {
        let setting = std::env::var_os("LIBCLANG_PATH").map(|value| {
            let path = Path::new(&value);
            format!(
                " LIBCLANG_PATH='{}' {}. Unset it to use libclang discovery, or set it to an installed libclang file or its directory.",
                path.display(),
                if path.exists() { "could not be loaded" } else { "does not exist" }
            )
        });
        let message = format!(
            "C++ import requires libclang: {error}.{setting} Install LLVM/Clang or set LIBCLANG_PATH to its library directory",
            setting = setting.as_deref().unwrap_or("")
        );
        let _ = CLANG_LOAD_FAILURE.set(message.clone());
        message
    })?;
    let importer = clang_sys::get_library()
        .ok_or("libclang has no loaded library")?
        .path()
        .to_owned();
    let index = Index::new(&clang, false, false);
    let mut parser = index.parser(header);
    let mut args = vec![
        "-x".to_owned(),
        "c++-header".to_owned(),
        "-std=c++17".to_owned(),
    ];
    args.extend_from_slice(arguments);
    let unit = parser
        .arguments(&args)
        .detailed_preprocessing_record(true)
        .parse()
        .map_err(|error| format!("cannot parse C++ header '{}': {error}", header.display()))?;
    let errors = unit
        .get_diagnostics()
        .into_iter()
        .filter(|diagnostic| {
            matches!(
                diagnostic.get_severity(),
                clang::diagnostic::Severity::Error | clang::diagnostic::Severity::Fatal
            )
        })
        .map(|diagnostic| {
            let location = diagnostic.get_location().get_file_location();
            format!(
                "{}:{}:{}: {}",
                location
                    .file
                    .map_or_else(|| header.to_owned(), |file| file.get_path())
                    .display(),
                location.line,
                location.column,
                diagnostic.get_text()
            )
        })
        .collect::<Vec<_>>();
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    let mut dependencies = BTreeSet::from([header.to_owned()]);
    let mut pending = vec![unit.get_entity()];
    while let Some(entity) = pending.pop() {
        if entity.get_kind() == EntityKind::InclusionDirective
            && let Some(file) = entity.get_file()
        {
            dependencies.insert(file.get_path());
        }
        pending.extend(entity.get_children());
    }
    let names = if inferred {
        let mut resolved = BTreeSet::new();
        for usage in selections {
            let candidate = usage
                .strip_suffix("_new")
                .or_else(|| usage.strip_suffix("_release"))
                .unwrap_or(usage);
            if let Some(name) = infer_selection(unit.get_entity(), candidate)? {
                resolved.insert(name);
            } else if macro_constant(unit.get_entity(), &index, &args, header, candidate).is_ok() {
                resolved.insert(format!("macro {candidate}"));
            }
        }
        resolved.into_iter().collect::<Vec<_>>()
    } else {
        selections.to_vec()
    };
    let declarations = names
        .iter()
        .map(|selection| {
            let resolve = || {
                if let Some(name) = selection.strip_prefix("macro ") {
                    return macro_constant(unit.get_entity(), &index, &args, header, name)
                        .map(Declaration::Constant);
                }
                let found = select(unit.get_entity(), selection);
                if matches!(found, Ok(Declaration::Constant(_))) {
                    validate_constant(&index, &args, header, selection)?;
                }
                if found.is_ok() || !selection.contains('<') {
                    return found;
                }
                if let Some(template) = primary_class_template(unit.get_entity(), selection)? {
                    return implicit_class(&index, &args, header, selection, template)
                        .map(Declaration::Class);
                }
                let Some(file_name) = header.file_name().and_then(|name| name.to_str()) else {
                    return found;
                };
                if file_name.contains('"') {
                    return found;
                }
                let probe = header.with_extension("zeo-cpp-probe.cpp");
                let contents =
                    format!("#include \"{file_name}\"\nauto zeo_cpp_probe = &{selection};\n");
                let unsaved = [Unsaved::new(&probe, contents)];
                let mut parser = index.parser(&probe);
                if let Ok(instantiated) = parser.arguments(&args).unsaved(&unsaved).parse()
                    && !instantiated.get_diagnostics().iter().any(|diagnostic| {
                        matches!(
                            diagnostic.get_severity(),
                            clang::diagnostic::Severity::Error | clang::diagnostic::Severity::Fatal
                        )
                    })
                    && let Some(reference) = probe_reference(instantiated.get_entity())
                {
                    return function(reference, selection)
                        .map(|function| Declaration::Functions(vec![function]));
                }
                found
            };
            resolve().map_err(|error| format!("selection '{selection}': {error}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok((declarations, names, dependencies, importer))
}

fn infer_selection(root: Entity<'_>, name: &str) -> Result<Option<String>, String> {
    let mut pending = vec![(root, String::new())];
    let mut names = BTreeSet::new();
    while let Some((parent, prefix)) = pending.pop() {
        for child in parent.get_children() {
            let Some(child_name) = child.get_name() else {
                continue;
            };
            if child.get_kind() == EntityKind::Namespace {
                pending.push((child, format!("{prefix}{child_name}::")));
            } else if child_name == name
                && matches!(
                    child.get_kind(),
                    EntityKind::ClassDecl
                        | EntityKind::StructDecl
                        | EntityKind::FunctionDecl
                        | EntityKind::VarDecl
                        | EntityKind::EnumConstantDecl
                )
            {
                names.insert(format!("{prefix}{name}"));
            }
        }
    }
    if names.len() > 1 {
        return Err(format!(
            "C++ name '{name}' is ambiguous; use an explicit selection block"
        ));
    }
    Ok(names.into_iter().next())
}

fn probe_reference(root: Entity<'_>) -> Option<Entity<'_>> {
    let mut pending = root
        .get_children()
        .into_iter()
        .find(|entity| entity.get_name().as_deref() == Some("zeo_cpp_probe"))?
        .get_children();
    while let Some(entity) = pending.pop() {
        if entity.get_kind() == EntityKind::DeclRefExpr
            && let Some(reference) = entity.get_reference()
            && reference.get_kind() == EntityKind::FunctionDecl
        {
            return Some(reference);
        }
        pending.extend(entity.get_children());
    }
    None
}

fn validate_constant(
    index: &Index<'_>,
    args: &[String],
    header: &Path,
    selection: &str,
) -> Result<(), String> {
    let file_name = header
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("C++ header name must be UTF-8")?;
    if file_name.contains('"') {
        return Err("C++ header name contains a quote".into());
    }
    let probe = header.with_extension("zeo-cpp-constant-probe.cpp");
    let contents =
        format!("#include \"{file_name}\"\nconstexpr auto zeo_cpp_probe = {selection};\n");
    let unsaved = [Unsaved::new(&probe, contents)];
    let unit = index
        .parser(&probe)
        .arguments(args)
        .unsaved(&unsaved)
        .parse()
        .map_err(|error| error.to_string())?;
    if let Some(error) = unit.get_diagnostics().into_iter().find(|diagnostic| {
        matches!(
            diagnostic.get_severity(),
            clang::diagnostic::Severity::Error | clang::diagnostic::Severity::Fatal
        )
    }) {
        return Err(format!(
            "C++ constant '{selection}' is not a usable compile-time value: {}",
            error.get_text()
        ));
    }
    Ok(())
}

fn macro_constant(
    root: Entity<'_>,
    index: &Index<'_>,
    args: &[String],
    header: &Path,
    name: &str,
) -> Result<Constant, String> {
    if name.is_empty()
        || !name.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
        || !name
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
    {
        return Err(format!("C++ macro '{name}' must be a single identifier"));
    }
    let definition = root
        .get_children()
        .into_iter()
        .filter(|entity| {
            entity.get_kind() == EntityKind::MacroDefinition
                && entity.get_name().as_deref() == Some(name)
        })
        .next_back()
        .ok_or_else(|| format!("C++ macro '{name}' was not found"))?;
    if definition.is_function_like_macro() {
        return Err(format!(
            "C++ macro '{name}' is function-like; select an object-like constant"
        ));
    }
    if context_dependent_macro(root, definition, &mut BTreeSet::new()) {
        return Err(format!(
            "C++ macro '{name}' depends on the expansion context"
        ));
    }
    let file_name = header
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("C++ header name must be UTF-8")?;
    if file_name.contains('"') {
        return Err("C++ header name contains a quote".into());
    }
    let probe = header.with_extension("zeo-cpp-macro-probe.cpp");
    let contents = format!(
        "#include \"{file_name}\"\nconstexpr auto zeo_cpp_probe = {name};\nconstexpr auto zeo_cpp_probe_size = sizeof({name});\n"
    );
    let unsaved = [Unsaved::new(&probe, contents)];
    let unit = index
        .parser(&probe)
        .arguments(args)
        .unsaved(&unsaved)
        .parse()
        .map_err(|error| error.to_string())?;
    if let Some(error) = unit.get_diagnostics().into_iter().find(|diagnostic| {
        matches!(
            diagnostic.get_severity(),
            clang::diagnostic::Severity::Error | clang::diagnostic::Severity::Fatal
        )
    }) {
        return Err(format!(
            "C++ macro '{name}' is not a supported compile-time value: {}",
            error.get_text()
        ));
    }
    let probe = unit
        .get_entity()
        .get_children()
        .into_iter()
        .find(|entity| entity.get_name().as_deref() == Some("zeo_cpp_probe"))
        .ok_or_else(|| format!("C++ macro '{name}' could not be evaluated"))?;
    let evaluated = probe
        .evaluate()
        .or_else(|| {
            probe
                .get_children()
                .into_iter()
                .find_map(|child| child.evaluate())
        })
        .ok_or_else(|| format!("C++ macro '{name}' could not be evaluated"))?;
    let (ty, value) = match evaluated {
        EvaluationResult::String(text) => {
            std::str::from_utf8(text.as_bytes())
                .map_err(|_| format!("C++ macro '{name}' string is not UTF-8"))?;
            let size = unit
                .get_entity()
                .get_children()
                .into_iter()
                .find(|entity| entity.get_name().as_deref() == Some("zeo_cpp_probe_size"))
                .and_then(|entity| entity.evaluate())
                .ok_or_else(|| format!("C++ macro '{name}' string size could not be evaluated"))?;
            let size = match size {
                EvaluationResult::SignedInteger(value) if value >= 0 => value as u64,
                EvaluationResult::UnsignedInteger(value) => value,
                _ => return Err(format!("C++ macro '{name}' string size is unsupported")),
            };
            if size != text.as_bytes().len() as u64 + 1 {
                return Err(format!(
                    "C++ macro '{name}' string contains an embedded NUL or is not a UTF-8 literal"
                ));
            }
            let mut literal = String::from("\"");
            for byte in text.as_bytes() {
                match byte {
                    b' '..=b'~' if *byte != b'\\' && *byte != b'"' => {
                        literal.push(char::from(*byte))
                    }
                    _ => literal.push_str(&format!("\\x{byte:02X}")),
                }
            }
            literal.push('"');
            (ValueType::Text, literal)
        }
        evaluated => {
            let ty = value_type(
                probe
                    .get_type()
                    .ok_or_else(|| format!("C++ macro '{name}' has no type"))?,
            )?;
            let value = scalar_constant_value(evaluated, &ty, name)?;
            (ty, value)
        }
    };
    Ok(Constant {
        ty,
        value,
        location: location(definition)?,
    })
}

fn context_dependent_macro(
    root: Entity<'_>,
    definition: Entity<'_>,
    seen: &mut BTreeSet<String>,
) -> bool {
    let Some(range) = definition.get_range() else {
        return true;
    };
    for token in range.tokenize() {
        let spelling = token.get_spelling();
        if matches!(
            spelling.as_str(),
            "__LINE__"
                | "__FILE__"
                | "__COUNTER__"
                | "__DATE__"
                | "__TIME__"
                | "__TIMESTAMP__"
                | "__BASE_FILE__"
                | "__INCLUDE_LEVEL__"
                | "##"
        ) {
            return true;
        }
        if seen.insert(spelling.clone())
            && let Some(nested) = root
                .get_children()
                .into_iter()
                .filter(|entity| {
                    entity.get_kind() == EntityKind::MacroDefinition
                        && entity.get_name().as_deref() == Some(spelling.as_str())
                })
                .next_back()
            && nested != definition
            && context_dependent_macro(root, nested, seen)
        {
            return true;
        }
    }
    false
}

fn primary_class_template<'tu>(
    root: Entity<'tu>,
    selection: &str,
) -> Result<Option<Entity<'tu>>, String> {
    let segments = split_top_level(selection, "::")?;
    let Some((last, namespaces)) = segments.split_last() else {
        return Ok(None);
    };
    let (name, args) = template_id(last)?;
    if args.is_none() {
        return Ok(None);
    }
    let mut parent = root;
    for namespace in namespaces {
        let Some(found) = parent.get_children().into_iter().find(|child| {
            child.get_kind() == EntityKind::Namespace
                && child.get_name().as_deref() == Some(*namespace)
        }) else {
            return Ok(None);
        };
        parent = found;
    }
    Ok(parent.get_children().into_iter().find(|child| {
        child.get_kind() == EntityKind::ClassTemplate && child.get_name().as_deref() == Some(name)
    }))
}

fn implicit_class(
    index: &Index<'_>,
    args: &[String],
    header: &Path,
    selection: &str,
    template: Entity<'_>,
) -> Result<Class, String> {
    let segments = split_top_level(selection, "::")?;
    let (_, concrete) = template_id(segments.last().unwrap())?;
    let concrete = concrete.unwrap();
    let parameters = template
        .get_children()
        .into_iter()
        .filter(|child| child.get_kind() == EntityKind::TemplateTypeParameter)
        .filter_map(|child| child.get_name())
        .collect::<Vec<_>>();
    if concrete.len() != parameters.len() {
        return Err(format!(
            "C++ class '{selection}' has unsupported template arguments"
        ));
    }
    let replacements = parameters.iter().zip(&concrete).collect::<BTreeMap<_, _>>();
    let mut constructors = Vec::new();
    let mut methods = Vec::new();
    let mut destructor = false;
    for member in template.get_children() {
        if member.get_accessibility() != Some(Accessibility::Public) {
            continue;
        }
        match member.get_kind() {
            EntityKind::Constructor => {
                let types = member
                    .get_arguments()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|arg| {
                        let name = arg
                            .get_type()
                            .ok_or("unknown C++ constructor parameter type")?
                            .get_display_name();
                        Ok(replacements
                            .get(&name)
                            .map_or(name.as_str(), |value| **value)
                            .to_owned())
                    })
                    .collect::<Result<Vec<String>, String>>()?;
                let declarations = types
                    .iter()
                    .enumerate()
                    .map(|(i, ty)| format!("{ty} arg{i}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let arguments = (0..types.len())
                    .map(|i| format!("arg{i}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let body = format!(
                    "{selection} zeo_cpp_probe({declarations}) {{ return {selection}({arguments}); }}"
                );
                constructors.push(probe_class_member(
                    index,
                    args,
                    header,
                    selection,
                    &body,
                    EntityKind::Constructor,
                )?);
            }
            EntityKind::Method if !member.is_virtual_method() => {
                let name = member.get_name().ok_or("unnamed C++ method")?;
                let body = format!("auto zeo_cpp_probe = &{selection}::{name};");
                methods.push(probe_class_member(
                    index,
                    args,
                    header,
                    &format!("{selection}::{name}"),
                    &body,
                    EntityKind::Method,
                )?);
            }
            EntityKind::Destructor => destructor = true,
            _ => {}
        }
    }
    Ok(Class {
        name: selection.into(),
        constructors,
        methods,
        destructor,
        location: location(template)?,
    })
}

fn probe_class_member(
    index: &Index<'_>,
    args: &[String],
    header: &Path,
    name: &str,
    body: &str,
    kind: EntityKind,
) -> Result<Function, String> {
    let file_name = header
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("C++ header name must be UTF-8")?;
    if file_name.contains('"') {
        return Err("C++ header name contains a quote".into());
    }
    let probe = header.with_extension("zeo-cpp-class-probe.cpp");
    let contents = format!("#include \"{file_name}\"\n{body}\n");
    let unsaved = [Unsaved::new(&probe, contents)];
    let mut parser = index.parser(&probe);
    let unit = parser
        .arguments(args)
        .unsaved(&unsaved)
        .parse()
        .map_err(|error| error.to_string())?;
    if let Some(error) = unit.get_diagnostics().into_iter().find(|diagnostic| {
        matches!(
            diagnostic.get_severity(),
            clang::diagnostic::Severity::Error | clang::diagnostic::Severity::Fatal
        )
    }) {
        return Err(format!(
            "C++ class member '{name}' is unsupported or ambiguous: {}",
            error.get_text()
        ));
    }
    let Some(entity) = unit
        .get_entity()
        .get_children()
        .into_iter()
        .find(|entity| entity.get_name().as_deref() == Some("zeo_cpp_probe"))
    else {
        return Err(format!("C++ class member '{name}' probe failed"));
    };
    let mut pending = entity.get_children();
    while let Some(child) = pending.pop() {
        if let Some(reference) = child.get_reference()
            && reference.get_kind() == kind
        {
            return function(reference, name);
        }
        pending.extend(child.get_children());
    }
    Err(format!("C++ class member '{name}' could not be resolved"))
}

fn select(root: Entity<'_>, selection: &str) -> Result<Declaration, String> {
    let mut parents = vec![root];
    let segments = split_top_level(selection, "::")?;
    for (index, segment) in segments.iter().enumerate() {
        let (base, arguments) = template_id(segment)?;
        let matches = parents
            .into_iter()
            .flat_map(|parent| parent.get_children())
            .filter(|child| child.get_name().as_deref() == Some(base))
            .flat_map(|child| {
                if let Some(arguments) = &arguments {
                    std::iter::once(child)
                        .chain(child.get_children())
                        .filter(|entity| template_matches(*entity, arguments))
                        .collect::<Vec<_>>()
                } else {
                    vec![child]
                }
            })
            .collect::<Vec<_>>();
        if index + 1 == segments.len() {
            return selected(matches, selection);
        }
        parents = matches
            .into_iter()
            .filter(|entity| {
                matches!(
                    entity.get_kind(),
                    EntityKind::Namespace
                        | EntityKind::ClassDecl
                        | EntityKind::StructDecl
                        | EntityKind::EnumDecl
                )
            })
            .collect();
    }
    Err("C++ selection must not be empty".into())
}

fn split_top_level<'a>(text: &'a str, separator: &str) -> Result<Vec<&'a str>, String> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut depth = 0;
    let mut index = 0;
    while index < text.len() {
        match text.as_bytes()[index] {
            b'<' => depth += 1,
            b'>' if depth == 0 => return Err(format!("unbalanced C++ template name '{text}'")),
            b'>' => depth -= 1,
            _ => {}
        }
        if depth == 0 && text.as_bytes()[index..].starts_with(separator.as_bytes()) {
            parts.push(&text[start..index]);
            index += separator.len();
            start = index;
            continue;
        }
        index += 1;
    }
    if depth != 0 {
        return Err(format!("unbalanced C++ template name '{text}'"));
    }
    parts.push(&text[start..]);
    if parts.iter().any(|part| part.is_empty()) {
        return Err(format!("invalid C++ qualified name '{text}'"));
    }
    Ok(parts)
}

fn template_id(segment: &str) -> Result<(&str, Option<Vec<&str>>), String> {
    let Some(start) = segment.find('<') else {
        return Ok((segment, None));
    };
    if !segment.ends_with('>') || start == 0 {
        return Err(format!(
            "invalid concrete C++ template selection '{segment}'"
        ));
    }
    let arguments = split_top_level(&segment[start + 1..segment.len() - 1], ",")?
        .into_iter()
        .map(str::trim)
        .collect::<Vec<_>>();
    if arguments.iter().any(|argument| argument.is_empty()) {
        return Err(format!(
            "invalid concrete C++ template selection '{segment}'"
        ));
    }
    Ok((&segment[..start], Some(arguments)))
}

fn template_matches(entity: Entity<'_>, expected: &[&str]) -> bool {
    let Some(actual) = entity.get_template_arguments() else {
        let display = entity.get_display_name().unwrap_or_default();
        let name = entity.get_name().unwrap_or_default();
        return display.replace(' ', "")
            == format!("{}<{}>", name, expected.join(",")).replace(' ', "");
    };
    actual.len() == expected.len()
        && actual.iter().zip(expected).all(|(actual, expected)| {
            let name = match actual {
                TemplateArgument::Type(ty) => ty.get_display_name(),
                TemplateArgument::Integral(signed, _) => signed.to_string(),
                _ => return false,
            };
            name.replace(' ', "") == expected.replace(' ', "")
        })
}

fn selected(matches: Vec<Entity<'_>>, name: &str) -> Result<Declaration, String> {
    let kinds = matches
        .iter()
        .map(|entity| entity.get_kind())
        .collect::<Vec<_>>();
    if kinds.iter().any(|kind| {
        !matches!(
            kind,
            EntityKind::ClassDecl
                | EntityKind::StructDecl
                | EntityKind::FunctionDecl
                | EntityKind::EnumConstantDecl
                | EntityKind::VarDecl
                | EntityKind::FieldDecl
        )
    }) || (kinds.contains(&EntityKind::FunctionDecl)
        && kinds.iter().any(|kind| *kind != EntityKind::FunctionDecl))
    {
        return Err(format!(
            "C++ declaration '{name}' is ambiguous or unsupported"
        ));
    }
    let classes = matches
        .iter()
        .filter(|entity| {
            matches!(
                entity.get_kind(),
                EntityKind::ClassDecl | EntityKind::StructDecl
            ) && entity.is_definition()
        })
        .collect::<Vec<_>>();
    if classes.len() == 1
        && matches.iter().all(|entity| {
            matches!(
                entity.get_kind(),
                EntityKind::ClassDecl | EntityKind::StructDecl
            )
        })
    {
        return class(*classes[0], name).map(Declaration::Class);
    }
    if classes.len() > 1 {
        return Err(format!("C++ declaration '{name}' is ambiguous"));
    }
    if matches.len() == 1
        && matches!(
            matches[0].get_kind(),
            EntityKind::EnumConstantDecl | EntityKind::VarDecl
        )
    {
        return constant(matches[0], name).map(Declaration::Constant);
    }
    if matches.len() == 1 && matches[0].get_kind() == EntityKind::FieldDecl {
        return field(matches[0], name).map(Declaration::Field);
    }
    let mut seen = std::collections::BTreeSet::new();
    let functions = matches
        .into_iter()
        .filter(|entity| entity.get_kind() == EntityKind::FunctionDecl)
        .filter(|entity| entity.get_usr().is_none_or(|usr| seen.insert(usr)))
        .collect::<Vec<_>>();
    if !functions.is_empty() {
        return functions
            .into_iter()
            .map(|entity| function(entity, name))
            .collect::<Result<Vec<_>, _>>()
            .map(Declaration::Functions);
    }
    Err(format!(
        "C++ declaration '{name}' was not found or is unsupported"
    ))
}

fn field(entity: Entity<'_>, name: &str) -> Result<Field, String> {
    if entity.get_accessibility() != Some(Accessibility::Public) {
        return Err(format!("C++ field '{name}' is not public"));
    }
    if entity.get_bit_field_width().is_some() {
        return Err(format!(
            "C++ field '{name}' is a bitfield; only scalar fields are supported"
        ));
    }
    let parent = entity
        .get_semantic_parent()
        .ok_or_else(|| format!("C++ field '{name}' has no class"))?;
    let ty = entity
        .get_type()
        .ok_or_else(|| format!("C++ field '{name}' has no type"))?;
    let readonly = ty.is_const_qualified();
    let value_ty = value_type(ty).map_err(|error| format!("C++ field '{name}': {error}"))?;
    if value_ty == ValueType::Void {
        return Err(format!("C++ field '{name}' cannot be void"));
    }
    Ok(Field {
        class: name.rsplit_once("::").map_or_else(
            || parent.get_name().unwrap_or_default(),
            |(class, _)| class.to_owned(),
        ),
        name: entity.get_name().unwrap_or_default(),
        ty: value_ty,
        readonly,
        location: location(entity)?,
    })
}

fn constant(entity: Entity<'_>, name: &str) -> Result<Constant, String> {
    if matches!(
        entity.get_accessibility(),
        Some(Accessibility::Private | Accessibility::Protected)
    ) {
        return Err(format!("C++ constant '{name}' is not public"));
    }
    let ty = if entity.get_kind() == EntityKind::EnumConstantDecl {
        entity
            .get_semantic_parent()
            .and_then(|parent| parent.get_enum_underlying_type())
    } else {
        entity.get_type()
    }
    .ok_or_else(|| format!("C++ constant '{name}' has no supported type"))?;
    let ty = value_type(ty)?;
    if ty == ValueType::Void {
        return Err(format!("C++ constant '{name}' cannot be void"));
    }
    let evaluated = if entity.get_kind() == EntityKind::EnumConstantDecl {
        let (signed, unsigned) = entity
            .get_enum_constant_value()
            .ok_or_else(|| format!("C++ enum constant '{name}' has no value"))?;
        if matches!(ty, ValueType::Unsigned(_)) {
            EvaluationResult::UnsignedInteger(unsigned)
        } else {
            EvaluationResult::SignedInteger(signed)
        }
    } else {
        entity
            .evaluate()
            .ok_or_else(|| format!("C++ constant '{name}' could not be evaluated"))?
    };
    let value = scalar_constant_value(evaluated, &ty, name)?;
    Ok(Constant {
        ty,
        value,
        location: location(entity)?,
    })
}

fn scalar_constant_value(
    evaluated: EvaluationResult,
    ty: &ValueType,
    name: &str,
) -> Result<String, String> {
    let value = match (evaluated, ty) {
        (EvaluationResult::SignedInteger(value), ValueType::Bool) => (value != 0).to_string(),
        (EvaluationResult::UnsignedInteger(value), ValueType::Bool) => (value != 0).to_string(),
        (EvaluationResult::SignedInteger(value), ValueType::Signed(_)) => value.to_string(),
        (EvaluationResult::UnsignedInteger(value), ValueType::Unsigned(_)) => value.to_string(),
        (EvaluationResult::SignedInteger(value), ValueType::Unsigned(_)) if value >= 0 => {
            value.to_string()
        }
        (EvaluationResult::UnsignedInteger(value), ValueType::Signed(_))
            if value <= i64::MAX as u64 =>
        {
            value.to_string()
        }
        (EvaluationResult::Float(value), ValueType::Float(_)) if value.is_finite() => {
            format!("{value:?}")
        }
        _ => return Err(format!("C++ constant '{name}' has an unsupported value")),
    };
    Ok(value)
}

fn class(entity: Entity<'_>, name: &str) -> Result<Class, String> {
    let mut constructors = Vec::new();
    let mut methods = Vec::new();
    let mut destructor = false;
    for member in entity.get_children() {
        if member.get_accessibility() != Some(Accessibility::Public) {
            continue;
        }
        match member.get_kind() {
            EntityKind::Constructor => constructors.push(function(member, name)?),
            EntityKind::Destructor => destructor = true,
            EntityKind::Method if !member.is_virtual_method() => {
                methods.push(function(
                    member,
                    &format!("{name}::{}", member.get_name().unwrap_or_default()),
                )?);
            }
            _ => {}
        }
    }
    Ok(Class {
        name: name.into(),
        constructors,
        methods,
        destructor,
        location: location(entity)?,
    })
}

fn function(entity: Entity<'_>, name: &str) -> Result<Function, String> {
    let origin = location(entity)?;
    let at_origin = |error: String| {
        format!(
            "{}:{}:{}: {error}",
            origin.path.display(),
            origin.line,
            origin.column
        )
    };
    let result = if entity.get_kind() == EntityKind::Constructor {
        ValueType::Void
    } else {
        value_type(
            entity
                .get_result_type()
                .ok_or_else(|| format!("C++ function '{name}' has no result type"))?,
        )
        .map_err(&at_origin)?
    };
    let arguments = entity.get_arguments().unwrap_or_default();
    let parameters =
        arguments
            .iter()
            .map(|argument| {
                value_type(argument.get_type().ok_or_else(|| {
                    format!("C++ function '{name}' has an unknown parameter type")
                })?)
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(&at_origin)?;
    let parameter_names = arguments
        .iter()
        .map(|argument| argument.get_name().unwrap_or_default())
        .collect();
    let may_throw = !matches!(
        entity.get_exception_specification(),
        Some(ExceptionSpecification::BasicNoexcept | ExceptionSpecification::DynamicNone)
    );
    Ok(Function {
        name: name.into(),
        result,
        parameters,
        parameter_names,
        static_method: entity.is_static_method(),
        const_method: entity.is_const_method(),
        may_throw,
        location: origin,
    })
}

fn value_type(value: Type<'_>) -> Result<ValueType, String> {
    let canonical = value.get_canonical_type();
    let kind = canonical.get_kind();
    let bits = canonical
        .get_sizeof()
        .ok()
        .and_then(|size| u8::try_from(size * 8).ok());
    match kind {
        TypeKind::Void => Ok(ValueType::Void),
        TypeKind::Bool => Ok(ValueType::Bool),
        TypeKind::Float => Ok(ValueType::Float(32)),
        TypeKind::Double => Ok(ValueType::Float(64)),
        TypeKind::SChar | TypeKind::Short | TypeKind::Int | TypeKind::Long | TypeKind::LongLong => {
            bits.map(ValueType::Signed)
                .ok_or_else(|| format!("unknown C++ width for {}", value.get_display_name()))
        }
        TypeKind::UChar
        | TypeKind::UShort
        | TypeKind::UInt
        | TypeKind::ULong
        | TypeKind::ULongLong => bits
            .map(ValueType::Unsigned)
            .ok_or_else(|| format!("unknown C++ width for {}", value.get_display_name())),
        _ => Err(format!(
            "unsupported C++ type '{}'; first imports accept scalars only",
            value.get_display_name()
        )),
    }
}

fn location(entity: Entity<'_>) -> Result<Location, String> {
    let origin = entity
        .get_location()
        .ok_or("C++ declaration has no source location")?
        .get_file_location();
    Ok(Location {
        path: origin
            .file
            .ok_or("C++ declaration has no source file")?
            .get_path(),
        line: origin.line,
        column: origin.column,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn resolves_headers_in_declared_order() {
        let root = std::env::temp_dir().join(format!(
            "zeo-cpp-headers-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let source = root.join("src/main.zeo");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join("native")).unwrap();
        std::fs::write(root.join("native/demo.hpp"), "").unwrap();
        let paths = [PathBuf::from("native")];
        assert_eq!(
            resolve_header(&root, &source, "demo.hpp", &paths).unwrap(),
            root.join("native/demo.hpp")
        );
        assert!(resolve_header(&root, &source, "../demo.hpp", &paths).is_err());
        assert!(
            resolve_header(&root, &source, "missing.hpp", &paths)
                .unwrap_err()
                .contains("not found")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn inspects_selected_overloads_and_public_class_methods() {
        let header = std::env::temp_dir().join(format!(
            "zeo-cpp-import-{}-{}.hpp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&header, "namespace demo {\nint answer(int value) noexcept;\nint answer(double scale);\nclass Accumulator { public: explicit Accumulator(int initial) noexcept; int add(int amount) const noexcept; static int add(double scale); ~Accumulator() noexcept; private: void hidden(); };\nvoid unsupported(int*);\n}\n").unwrap();
        let found = inspect(
            &header,
            &["demo::answer".into(), "demo::Accumulator".into()],
            &[],
        );
        let found = match found {
            Err(error) if error.contains("requires libclang") => {
                assert!(error.contains("LIBCLANG_PATH"), "{error}");
                assert_eq!(
                    inspect(&header, &["demo::answer".into()], &[]).unwrap_err(),
                    error
                );
                let _ = std::fs::remove_file(&header);
                return;
            }
            other => other.unwrap(),
        };
        let Declaration::Functions(overloads) = &found[0] else {
            panic!("expected function overloads: {found:?}");
        };
        assert_eq!(overloads.len(), 2);
        assert!(overloads.iter().any(|function| !function.may_throw));
        assert!(overloads.iter().any(|function| function.may_throw));
        assert!(
            overloads
                .iter()
                .any(|function| function.parameter_names == ["value"])
        );
        assert!(
            overloads
                .iter()
                .any(|function| function.parameter_names == ["scale"])
        );
        let Declaration::Class(class) = &found[1] else {
            panic!("expected class: {found:?}");
        };
        assert_eq!(class.constructors.len(), 1);
        assert_eq!(class.constructors[0].parameter_names, ["initial"]);
        assert_eq!(class.methods.len(), 2);
        assert!(
            class
                .methods
                .iter()
                .any(|method| method.parameter_names == ["amount"])
        );
        assert!(class.methods.iter().any(|method| method.const_method));
        assert!(class.methods.iter().any(|method| method.static_method));
        assert!(class.destructor);
        assert_eq!(class.location.line, 4);
        let missing = inspect(&header, &["demo::missing".into()], &[]).unwrap_err();
        assert!(missing.contains("not found"), "{missing}");
        let unsupported = inspect(&header, &["demo::unsupported".into()], &[]).unwrap_err();
        assert!(
            unsupported.contains("unsupported C++ type 'int *'"),
            "{unsupported}"
        );
        assert!(
            unsupported.contains(&header.display().to_string()),
            "{unsupported}"
        );
        let _ = std::fs::remove_file(&header);
    }

    #[test]
    fn invalid_or_conflicting_header_names_get_unique_fallbacks() {
        let function = Function {
            name: "example".into(),
            result: ValueType::Void,
            parameters: vec![ValueType::Signed(32); 7],
            parameter_names: vec![
                "".into(),
                "p0".into(),
                "fn".into(),
                "self".into(),
                "outcome".into(),
                "amount".into(),
                "amount".into(),
            ],
            static_method: false,
            const_method: false,
            may_throw: true,
            location: Location {
                path: PathBuf::new(),
                line: 0,
                column: 0,
            },
        };
        let names = zeo_parameter_names(&function, true);
        assert_eq!(names, ["p0_", "p0", "p2", "p3", "p4", "amount", "p6"]);
    }

    #[test]
    fn inspects_explicit_function_and_class_specializations() {
        let header = std::env::temp_dir().join(format!(
            "zeo-cpp-templates-{}-{}.hpp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&header, "namespace demo {\ntemplate<class T> T twice(T value) noexcept { return value + value; }\ntemplate<> int twice<int>(int value) noexcept { return value + value; }\ntemplate<class T> struct Box { T get() const noexcept; };\ntemplate<> struct Box<int> { int get() const noexcept; };\n}\n").unwrap();
        let found = inspect(
            &header,
            &["demo::twice<int>".into(), "demo::Box<int>".into()],
            &[],
        );
        if found
            .as_ref()
            .is_err_and(|error| error.contains("requires libclang"))
        {
            let _ = std::fs::remove_file(&header);
            return;
        }
        let found = found.unwrap();
        assert!(matches!(&found[0], Declaration::Functions(functions) if functions.len() == 1));
        assert!(matches!(&found[1], Declaration::Class(class) if class.methods.len() == 1));
        let _ = std::fs::remove_file(&header);
    }

    #[test]
    fn inspects_implicit_class_template_specialization() {
        let header = std::env::temp_dir().join(format!(
            "zeo-cpp-implicit-{}-{}.hpp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&header, "namespace demo { template<class T> struct Box { Box(T value) : value(value) {} T get() const noexcept { return value; } T value; }; }\n").unwrap();
        let found = inspect(&header, &["demo::Box<int>".into()], &[]);
        if found
            .as_ref()
            .is_err_and(|error| error.contains("requires libclang"))
        {
            std::fs::remove_file(&header).unwrap();
            return;
        }
        let found = found.unwrap();
        assert!(
            matches!(&found[0], Declaration::Class(class) if class.constructors.len() == 1 && class.constructors[0].parameters == [ValueType::Signed(32)] && class.methods.len() == 1 && class.methods[0].result == ValueType::Signed(32))
        );
        std::fs::write(&header, "namespace demo { template<class T> struct Box { T get() const; T get(int) const; }; }\n").unwrap();
        let error = inspect(&header, &["demo::Box<int>".into()], &[]).unwrap_err();
        assert!(
            error.contains("unsupported or ambiguous") && error.contains("get"),
            "{error}"
        );
        std::fs::remove_file(&header).unwrap();
    }

    #[test]
    fn concurrent_cpp_imports_keep_declarations_consistent() {
        let header = std::env::temp_dir().join(format!(
            "zeo-cpp-parallel-{}-{}.hpp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(
            &header,
            "namespace demo { int twice(int value) noexcept { return value + value; } }\n",
        )
        .unwrap();
        let sample = inspect(&header, &["demo::twice".into()], &[]);
        if sample
            .as_ref()
            .is_err_and(|error| error.contains("requires libclang"))
        {
            let _ = std::fs::remove_file(&header);
            return;
        }
        let sample = sample.unwrap();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                let header = &header;
                let sample = &sample;
                scope.spawn(move || {
                    for _ in 0..5 {
                        assert_eq!(
                            inspect(header, &["demo::twice".into()], &[]).unwrap(),
                            *sample
                        );
                    }
                });
            }
        });
        let _ = std::fs::remove_file(&header);
    }

    #[test]
    fn concurrent_cached_cpp_imports_rebuild_after_header_edit() {
        let root = std::env::temp_dir().join(format!(
            "zeo-cpp-parallel-cache-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let cache = root.join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        let header = root.join("api.hpp");
        let included = root.join("detail.hpp");
        std::fs::write(&header, "#include \"detail.hpp\"\n").unwrap();
        let names = ["demo::answer".into()];
        for ty in ["int", "long long"] {
            std::fs::write(
                &included,
                format!("namespace demo {{ {ty} answer() noexcept; }}\n"),
            )
            .unwrap();
            let expected = if ty == "int" { 32 } else { 64 };
            let first = inspect_cached(&header, &names, &[], &cache);
            if first
                .as_ref()
                .is_err_and(|error| error.contains("requires libclang"))
            {
                std::fs::remove_dir_all(&root).unwrap();
                return;
            }
            first.unwrap();
            std::thread::scope(|scope| {
                for _ in 0..8 {
                    let header = &header;
                    let cache = &cache;
                    let names = &names;
                    scope.spawn(move || {
                        for _ in 0..5 {
                            let result = inspect_cached(header, names, &[], cache).unwrap();
                            assert!(matches!(&result.declarations[0], Declaration::Functions(functions) if functions[0].result == ValueType::Signed(expected)));
                        }
                    });
                }
            });
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn cached_import_tracks_transitive_headers_and_corruption() {
        let root = std::env::temp_dir().join(format!(
            "zeo-cpp-cache-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let cache = root.join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        let header = root.join("api.hpp");
        let included = root.join("detail.hpp");
        std::fs::write(&header, "#include \"detail.hpp\"\n").unwrap();
        std::fs::write(&included, "namespace demo { int answer() noexcept; }\n").unwrap();
        let names = ["demo::answer".into()];
        let first = inspect_cached(&header, &names, &[], &cache);
        if first
            .as_ref()
            .is_err_and(|error| error.contains("requires libclang"))
        {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        let first = first.unwrap();
        assert!(
            matches!(&first.declarations[0], Declaration::Functions(functions) if functions[0].result == ValueType::Signed(32))
        );
        let reused = inspect_cached(&header, &names, &[], &cache).unwrap();
        assert_eq!(reused.declarations, first.declarations);
        assert_eq!(reused.identity, first.identity);
        let path = std::fs::read_dir(&cache)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let saved: CachedInspection =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let payload: InspectionPayload = serde_json::from_str(&saved.payload).unwrap();
        assert!(payload.dependencies.contains_key(&included));
        std::fs::write(
            &included,
            "namespace demo { long long answer() noexcept; }\n",
        )
        .unwrap();
        let changed = inspect_cached(&header, &names, &[], &cache).unwrap();
        assert!(
            matches!(&changed.declarations[0], Declaration::Functions(functions) if functions[0].result == ValueType::Signed(64))
        );
        std::fs::write(&path, b"corrupt").unwrap();
        assert_eq!(
            inspect_cached(&header, &names, &[], &cache)
                .unwrap()
                .declarations,
            changed.declarations
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

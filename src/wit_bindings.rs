//! Generated Zeo and C edges for the selected synchronous WIT world.
//! The WIT package closure, not a checked-in adapter, determines the bindings.

use crate::{check, diagnostics, fingerprint, packages, project, syntax, wit};
use std::path::{Path, PathBuf};
use wit_parser::{FunctionKind, Type, TypeDefKind, WorldItem, WorldKey};

#[derive(Clone)]
struct Record {
    name: String,
    wit_id: wit_parser::TypeId,
    fields: Vec<(String, String)>,
    import_c: String,
    export_c: String,
}

#[derive(Clone)]
struct Function {
    wit_name: String,
    zeo_name: String,
    c_name: String,
    binder_name: String,
    parameters: Vec<String>,
    result: String,
}

pub(crate) struct Prepared {
    pub(crate) identity: String,
    pub(crate) world: String,
    pub(crate) wit_directory: PathBuf,
    source_files: Vec<(String, String)>,
    records: Vec<Record>,
    imports: Vec<Function>,
    exports: Vec<Function>,
}

fn pascal(name: &str) -> Result<String, String> {
    names(name)?;
    Ok(name
        .split('-')
        .map(|part| {
            let mut chars = part.chars();
            chars.next().unwrap().to_ascii_uppercase().to_string() + chars.as_str()
        })
        .collect())
}

fn names(name: &str) -> Result<(String, String), String> {
    if !name
        .bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        || name.is_empty()
    {
        return Err(format!(
            "WIT name {name:?} cannot be represented as a Zeo identifier"
        ));
    }
    let zeo = name.replace('-', "_");
    if zeo.starts_with('_') || zeo.ends_with('_') || zeo.contains("__") {
        return Err(format!(
            "WIT name {name:?} cannot be represented as a Zeo identifier"
        ));
    }
    Ok((zeo.clone(), zeo))
}

fn scalar(ty: Type) -> Result<&'static str, String> {
    Ok(match ty {
        Type::Bool => "bool",
        Type::U8 => "u8",
        Type::U16 => "u16",
        Type::U32 | Type::Char => "u32",
        Type::U64 => "u64",
        Type::S8 => "i8",
        Type::S16 => "i16",
        Type::S32 => "i32",
        Type::S64 => "i64",
        Type::F32 => "f32",
        Type::F64 => "f64",
        _ => {
            return Err(format!(
                "WIT type {ty:?} needs a generated aggregate binding"
            ));
        }
    })
}

fn records(resolved: &wit::Resolved) -> Result<Vec<Record>, String> {
    let world = &resolved.resolve.worlds[resolved.world_id];
    let mut records = Vec::new();
    for item in world.imports.values().chain(world.exports.values()) {
        let WorldItem::Interface { id, .. } = item else {
            continue;
        };
        let interface = &resolved.resolve.interfaces[*id];
        let interface_name = interface
            .name
            .as_deref()
            .ok_or("inline WIT interfaces are not supported yet")?;
        let package = &resolved.resolve.packages
            [interface.package.ok_or("WIT interface has no package")?]
        .name;
        let c_prefix = format!(
            "{}_{}_{}",
            names(&package.namespace)?.1,
            names(&package.name)?.1,
            names(interface_name)?.1
        );
        for (name, &wit_id) in &interface.types {
            if records
                .iter()
                .any(|record: &Record| record.wit_id == wit_id)
            {
                continue;
            }
            let definition = &resolved.resolve.types[wit_id];
            let TypeDefKind::Record(record) = &definition.kind else {
                return Err(format!(
                    "WIT interface type {name} needs a non-record binding"
                ));
            };
            let fields = record
                .fields
                .iter()
                .map(|field| Ok((names(&field.name)?.0, scalar(field.ty)?.to_owned())))
                .collect::<Result<Vec<_>, String>>()?;
            let name = format!("{}{}", pascal(interface_name)?, pascal(name)?);
            let c = format!(
                "{c_prefix}_{}{}_t",
                names(&definition.name.clone().unwrap_or_default())?.1,
                ""
            );
            records.push(Record {
                name,
                wit_id,
                fields,
                import_c: c.clone(),
                export_c: format!("exports_{c}"),
            });
        }
    }
    Ok(records)
}

fn value_type(ty: Type, records: &[Record]) -> Result<String, String> {
    if let Type::Id(id) = ty {
        return records
            .iter()
            .find(|record| record.wit_id == id)
            .map(|record| record.name.clone())
            .ok_or_else(|| format!("WIT type {ty:?} needs a generated aggregate binding"));
    }
    scalar(ty).map(str::to_owned)
}

fn functions(
    resolved: &wit::Resolved,
    records: &[Record],
    imports: bool,
) -> Result<Vec<Function>, String> {
    let world = &resolved.resolve.worlds[resolved.world_id];
    let world_c = names(&world.name)?.1;
    let items = if imports {
        &world.imports
    } else {
        &world.exports
    };
    let mut result = Vec::new();
    for (key, item) in items {
        let mut append = |name: &str,
                          function: &wit_parser::Function,
                          zeo_prefix: &str,
                          c_prefix: &str|
         -> Result<(), String> {
            if function.kind != FunctionKind::Freestanding {
                return Err(format!(
                    "WIT function {} is not synchronous and freestanding",
                    function.name
                ));
            }
            let (zeo_name, c_name) = names(name)?;
            let parameters = function
                .params
                .iter()
                .map(|parameter| value_type(parameter.ty, records))
                .collect::<Result<Vec<_>, _>>()?;
            let result_type = function
                .result
                .map(|ty| value_type(ty, records))
                .transpose()?
                .unwrap_or("void".into());
            let binder_name = format!(
                "{}{c_prefix}_{c_name}",
                if imports { "" } else { "exports_" }
            );
            let bridged = parameters
                .iter()
                .chain([&result_type])
                .any(|ty| records.iter().any(|record| &record.name == ty));
            result.push(Function {
                wit_name: format!("{zeo_prefix}{name}"),
                zeo_name: format!("{zeo_prefix}{zeo_name}"),
                c_name: if imports && bridged {
                    format!("{binder_name}_zeo_bridge")
                } else {
                    binder_name.clone()
                },
                binder_name,
                parameters,
                result: result_type,
            });
            Ok(())
        };
        match item {
            WorldItem::Function(function) => {
                let WorldKey::Name(name) = key else {
                    return Err("anonymous WIT function binding is unsupported".into());
                };
                append(name, function, "", &world_c)?;
            }
            WorldItem::Interface { id, .. } => {
                let interface = &resolved.resolve.interfaces[*id];
                let name = interface
                    .name
                    .as_deref()
                    .ok_or("inline WIT interfaces are not supported yet")?;
                let package = interface.package.ok_or("WIT interface has no package")?;
                let package = &resolved.resolve.packages[package].name;
                let zeo_prefix = format!("{}_", names(name)?.0);
                let c_prefix = format!(
                    "{}_{}_{}",
                    names(&package.namespace)?.1,
                    names(&package.name)?.1,
                    names(name)?.1
                );
                for (name, function) in &interface.functions {
                    append(name, function, &zeo_prefix, &c_prefix)?;
                }
            }
            WorldItem::Type { .. } => {
                return Err("WIT world type bindings need aggregate generation".into());
            }
        }
    }
    Ok(result)
}

fn write_if_changed(path: &Path, contents: &[u8]) -> Result<(), String> {
    if std::fs::read(path).ok().as_deref() == Some(contents) {
        return Ok(());
    }
    std::fs::write(path, contents).map_err(|error| format!("{}: {error}", path.display()))
}

fn materialize(resolved: &wit::Resolved, directory: &Path) -> Result<(), String> {
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    for (index, (_, files)) in resolved.packages.iter().enumerate() {
        let destination = if index == 0 {
            directory.to_path_buf()
        } else {
            directory.join("deps").join(format!("dependency-{index}"))
        };
        std::fs::create_dir_all(&destination).map_err(|error| error.to_string())?;
        for (source, contents) in files {
            let file = Path::new(source)
                .file_name()
                .ok_or_else(|| format!("WIT file {source:?} has no name"))?;
            write_if_changed(&destination.join(file), contents.as_bytes())?;
        }
    }
    Ok(())
}

fn generated_source(records: &[Record], imports: &[Function]) -> String {
    let mut source = String::from("// Generated from the selected WIT world. Do not edit.\n");
    for record in records {
        source.push_str(&format!("pub repr(C) struct {} {{ ", record.name));
        for (name, ty) in &record.fields {
            source.push_str(&format!("pub {name}: {ty}, "));
        }
        source.push_str("}\n");
    }
    for function in imports {
        let parameters = function
            .parameters
            .iter()
            .enumerate()
            .map(|(index, ty)| format!("p{index}: {ty}"))
            .collect::<Vec<_>>()
            .join(", ");
        let arguments = (0..function.parameters.len())
            .map(|index| format!("p{index}"))
            .collect::<Vec<_>>()
            .join(", ");
        source.push_str(&format!(
            "extern C fn {}({parameters}) -> {};\n",
            function.c_name, function.result
        ));
        source.push_str(&format!(
            "pub fn {}({parameters}) -> {} {{\n    unsafe {{ ",
            function.zeo_name, function.result
        ));
        if function.result != "void" {
            source.push_str("return ");
        }
        source.push_str(&format!("{}({arguments}); }}\n", function.c_name));
        if function.result == "void" {
            source.push_str("    return;\n");
        }
        source.push_str("}\n");
    }
    source
}

pub(crate) fn prepare(
    graph: &mut packages::Graph,
    world: &str,
) -> Result<Option<Prepared>, String> {
    if world == "wasi:cli/command@0.3.0" {
        return Ok(None);
    }
    let resolved = wit::resolve_full(graph, world)?;
    let records = records(&resolved)?;
    let imports = functions(&resolved, &records, true)?;
    let exports = functions(&resolved, &records, false)?;
    let root = &graph.packages[&graph.root];
    let directory = root.directory.join("build/.zeo-wit").join(format!(
        "{}-{}",
        fingerprint::bytes(world.as_bytes()),
        resolved.identity
    ));
    let wit_directory = directory.join("wit");
    materialize(&resolved, &wit_directory)?;
    let module = directory.join("module");
    std::fs::create_dir_all(&module).map_err(|error| error.to_string())?;
    write_if_changed(
        &module.join("generated.zeo"),
        generated_source(&records, &imports).as_bytes(),
    )?;
    if graph.packages[&graph.root]
        .directory
        .join(&graph.packages[&graph.root].manifest.package.source_root)
        .join("wit")
        .exists()
    {
        return Err(
            "component bindings reserve the `wit` Zeo module; rename the source module".into(),
        );
    }
    let root = graph.packages.get_mut(&graph.root).unwrap();
    root.generated.insert("wit".into(), module.clone());
    root.wit_generated = Some(module);
    Ok(Some(Prepared {
        identity: resolved.identity,
        world: world.to_owned(),
        wit_directory,
        source_files: resolved.source_files,
        records,
        imports,
        exports,
    }))
}

fn c_type(name: &str) -> &'static str {
    match name {
        "bool" => "bool",
        "u8" => "uint8_t",
        "u16" => "uint16_t",
        "u32" => "uint32_t",
        "u64" => "uint64_t",
        "i8" => "int8_t",
        "i16" => "int16_t",
        "i32" => "int32_t",
        "i64" => "int64_t",
        "f32" => "float",
        "f64" => "double",
        _ => "void",
    }
}

fn record<'a>(bindings: &'a Prepared, name: &str) -> Option<&'a Record> {
    bindings.records.iter().find(|record| record.name == name)
}

fn zeo_c_type(
    bindings: &Prepared,
    types: &std::collections::BTreeMap<String, String>,
    name: &str,
) -> String {
    if record(bindings, name).is_some() {
        types[name].clone()
    } else {
        c_type(name).into()
    }
}

fn binding_c_type(bindings: &Prepared, name: &str, export: bool) -> String {
    match record(bindings, name) {
        Some(record) if export => record.export_c.clone(),
        Some(record) => record.import_c.clone(),
        None => c_type(name).into(),
    }
}

fn binder_parameters(bindings: &Prepared, function: &Function, export: bool) -> String {
    let mut parameters = function
        .parameters
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let ty = binding_c_type(bindings, name, export);
            format!(
                "{ty}{} p{index}",
                if record(bindings, name).is_some() {
                    "*"
                } else {
                    ""
                }
            )
        })
        .collect::<Vec<_>>();
    if record(bindings, &function.result).is_some() {
        parameters.push(format!(
            "{}* ret",
            binding_c_type(bindings, &function.result, export)
        ));
    }
    parameters.join(", ")
}

fn zeo_parameters(
    bindings: &Prepared,
    types: &std::collections::BTreeMap<String, String>,
    function: &Function,
) -> String {
    function
        .parameters
        .iter()
        .enumerate()
        .map(|(index, name)| format!("{} p{index}", zeo_c_type(bindings, types, name)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn import_bridge(
    bindings: &Prepared,
    types: &std::collections::BTreeMap<String, String>,
    function: &Function,
) -> String {
    let mut source = format!(
        "{} {}({}) {{\n",
        zeo_c_type(bindings, types, &function.result),
        function.c_name,
        zeo_parameters(bindings, types, function)
    );
    let mut arguments = Vec::new();
    for (index, name) in function.parameters.iter().enumerate() {
        if let Some(record) = record(bindings, name) {
            source.push_str(&format!(
                "  {} c{index}; memcpy(&c{index}, &p{index}, sizeof(c{index}));\n",
                record.import_c
            ));
            arguments.push(format!("&c{index}"));
        } else {
            arguments.push(format!("p{index}"));
        }
    }
    if let Some(record) = record(bindings, &function.result) {
        source.push_str(&format!("  {} c_ret;\n", record.import_c));
        arguments.push("&c_ret".into());
        source.push_str(&format!(
            "  {}({});\n",
            function.binder_name,
            arguments.join(", ")
        ));
        source.push_str(&format!(
            "  {} result; memcpy(&result, &c_ret, sizeof(result)); return result;\n",
            types[&function.result]
        ));
    } else {
        source.push_str(&format!(
            "  {}{}({});\n",
            if function.result == "void" {
                ""
            } else {
                "return "
            },
            function.binder_name,
            arguments.join(", ")
        ));
    }
    source.push_str("}\n");
    source
}

fn export_bridge(
    bindings: &Prepared,
    types: &std::collections::BTreeMap<String, String>,
    function: &Function,
    symbol: &str,
) -> String {
    let zeo_result = zeo_c_type(bindings, types, &function.result);
    let mut source = format!(
        "extern {zeo_result} {symbol}({});\n",
        zeo_parameters(bindings, types, function)
    );
    let binder_result = if record(bindings, &function.result).is_some() {
        "void".into()
    } else {
        binding_c_type(bindings, &function.result, true)
    };
    source.push_str(&format!(
        "{binder_result} {}({}) {{\n",
        function.binder_name,
        binder_parameters(bindings, function, true)
    ));
    let mut arguments = Vec::new();
    for (index, name) in function.parameters.iter().enumerate() {
        if record(bindings, name).is_some() {
            source.push_str(&format!(
                "  {} z{index}; memcpy(&z{index}, p{index}, sizeof(z{index}));\n",
                types[name]
            ));
            arguments.push(format!("z{index}"));
        } else {
            arguments.push(format!("p{index}"));
        }
    }
    if record(bindings, &function.result).is_some() {
        source.push_str(&format!(
            "  {zeo_result} result = {symbol}({}); memcpy(ret, &result, sizeof(result));\n",
            arguments.join(", ")
        ));
    } else {
        source.push_str(&format!(
            "  {}{symbol}({});\n",
            if function.result == "void" {
                ""
            } else {
                "return "
            },
            arguments.join(", ")
        ));
    }
    source.push_str("}\n");
    source
}

pub(crate) fn export_adapters(
    bindings: &Prepared,
    program: &check::Program,
    project: &project::Project,
) -> Result<String, crate::diagnostics::Failure> {
    let world_c = bindings
        .world
        .split('/')
        .next_back()
        .unwrap()
        .split('@')
        .next()
        .unwrap()
        .replace('-', "_");
    let mut source = format!("#include \"{world_c}.h\"\n#include <string.h>\n");
    let mut types = std::collections::BTreeMap::new();
    for record in &bindings.records {
        let Some(definition) = program.types.definitions.iter().find(|definition| {
            definition.name.rsplit("::").next() == Some(record.name.as_str())
                && matches!(&definition.shape, crate::aggregate::Shape::Record { file, .. } if project.sources[*file].wit_generated)
        }) else { continue; };
        let c_name = definition.key.c_name();
        source.push_str("typedef struct {\n");
        for (name, ty) in &record.fields {
            source.push_str(&format!("  {} {name};\n", c_type(ty)));
        }
        source.push_str(&format!("}} {c_name};\n"));
        let peers = [
            bindings
                .imports
                .iter()
                .any(|function| {
                    function
                        .parameters
                        .iter()
                        .chain([&function.result])
                        .any(|ty| ty == &record.name)
                })
                .then_some(&record.import_c),
            bindings
                .exports
                .iter()
                .any(|function| {
                    function
                        .parameters
                        .iter()
                        .chain([&function.result])
                        .any(|ty| ty == &record.name)
                })
                .then_some(&record.export_c),
        ];
        for peer in peers.into_iter().flatten() {
            source.push_str(&format!("_Static_assert(sizeof({c_name}) == sizeof({peer}), \"WIT record size mismatch\");\n"));
            source.push_str(&format!("_Static_assert(_Alignof({c_name}) == _Alignof({peer}), \"WIT record alignment mismatch\");\n"));
            for (field, _) in &record.fields {
                source.push_str(&format!("_Static_assert(offsetof({c_name}, {field}) == offsetof({peer}, {field}), \"WIT record field mismatch\");\n"));
            }
        }
        types.insert(record.name.clone(), c_name);
    }
    for import in &bindings.imports {
        if import.c_name != import.binder_name
            && import
                .parameters
                .iter()
                .chain([&import.result])
                .filter(|name| record(bindings, name).is_some())
                .all(|name| types.contains_key(name))
        {
            source.push_str(&import_bridge(bindings, &types, import));
        }
    }
    for export in &bindings.exports {
        let matches = program
            .functions
            .iter()
            .filter(|function| {
                project.sources[function.file].module == project.entry
                    && function.public
                    && project.sources[function.file].text[function.offset..]
                        .starts_with(&export.zeo_name)
            })
            .collect::<Vec<_>>();
        let [function] = matches.as_slice() else {
            let message = format!(
                "WIT export `{}` requires exactly one public Zeo `fn {}` in the component root module",
                export.wit_name, export.zeo_name
            );
            let (path, contents, offset) = bindings.wit_location(&export.wit_name);
            return Err(diagnostics::Failure::source(
                syntax::Diagnostic::new(offset, message),
                Path::new(path),
                contents,
            ));
        };
        let function = *function;
        let actual = function
            .parameters
            .iter()
            .map(|(_, ty)| {
                if let check::Type::Aggregate(key) = ty
                    && let Some((name, _)) = types.iter().find(|(_, c)| *c == &key.c_name())
                {
                    return name.clone();
                }
                ty.name()
            })
            .collect::<Vec<_>>();
        let result_name = if let check::Type::Aggregate(key) = function.result {
            types
                .iter()
                .find(|(_, c)| *c == &key.c_name())
                .map_or_else(|| function.result.name(), |(name, _)| name.clone())
        } else {
            function.result.name()
        };
        if actual != export.parameters || result_name != export.result {
            let (path, contents, offset) = bindings.wit_location(&export.wit_name);
            return Err(project.sources[function.file].diagnostic(
                syntax::Diagnostic::new(
                    function.offset,
                    format!(
                        "WIT export `{}` expects fn {}({}) -> {}; found ({}) -> {}",
                        export.wit_name,
                        export.zeo_name,
                        export.parameters.join(", "),
                        export.result,
                        actual.join(", "),
                        result_name
                    ),
                )
                .related(diagnostics::Label::new(
                    Path::new(path),
                    contents,
                    offset,
                    None,
                    "WIT contract declared here".into(),
                )),
            ));
        }
        source.push_str(&export_bridge(bindings, &types, export, &function.symbol));
    }
    Ok(source)
}

impl Prepared {
    fn wit_location(&self, name: &str) -> (&str, &str, usize) {
        for (path, contents) in &self.source_files {
            if let Some(offset) = contents.find(&format!("{}:", name.rsplit('.').next().unwrap())) {
                return (path, contents, offset);
            }
        }
        let (path, contents) = &self.source_files[0];
        (path, contents, 0)
    }
}

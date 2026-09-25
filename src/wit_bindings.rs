//! Generated Zeo and C edges for the selected synchronous WIT world.
//! The WIT package closure, not a checked-in adapter, determines the bindings.

use crate::{check, diagnostics, fingerprint, packages, project, syntax, wit};
use std::path::{Path, PathBuf};
use wit_parser::{FunctionKind, Type, WorldItem, WorldKey};

#[derive(Clone)]
struct Function {
    wit_name: String,
    zeo_name: String,
    c_name: String,
    parameters: Vec<String>,
    result: String,
}

pub(crate) struct Prepared {
    pub(crate) identity: String,
    pub(crate) world: String,
    pub(crate) wit_directory: PathBuf,
    source_files: Vec<(String, String)>,
    exports: Vec<Function>,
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

fn functions(resolved: &wit::Resolved, imports: bool) -> Result<Vec<Function>, String> {
    let world = &resolved.resolve.worlds[resolved.world_id];
    let world_c = names(&world.name)?.1;
    let items = if imports {
        &world.imports
    } else {
        &world.exports
    };
    let mut result = Vec::new();
    for (key, item) in items {
        let WorldItem::Function(function) = item else {
            return Err(format!(
                "WIT world {} has an interface or type binding that needs generated aggregate support",
                world.name
            ));
        };
        if function.kind != FunctionKind::Freestanding {
            return Err(format!(
                "WIT function {} is not synchronous and freestanding",
                function.name
            ));
        }
        let WorldKey::Name(name) = key else {
            return Err("anonymous WIT interface bindings are not supported yet".into());
        };
        let (zeo_name, c_name) = names(name)?;
        let parameters = function
            .params
            .iter()
            .map(|parameter| scalar(parameter.ty).map(str::to_owned))
            .collect::<Result<Vec<_>, _>>()?;
        let result_type = function
            .result
            .map(scalar)
            .transpose()?
            .unwrap_or("void")
            .to_owned();
        result.push(Function {
            wit_name: name.clone(),
            zeo_name,
            c_name: if imports {
                format!("{world_c}_{c_name}")
            } else {
                format!("exports_{world_c}_{c_name}")
            },
            parameters,
            result: result_type,
        });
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

fn generated_source(imports: &[Function]) -> String {
    let mut source = String::from("// Generated from the selected WIT world. Do not edit.\n");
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
    let imports = functions(&resolved, true)?;
    let exports = functions(&resolved, false)?;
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
        generated_source(&imports).as_bytes(),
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
    graph
        .packages
        .get_mut(&graph.root)
        .unwrap()
        .generated
        .insert("wit".into(), module);
    Ok(Some(Prepared {
        identity: resolved.identity,
        world: world.to_owned(),
        wit_directory,
        source_files: resolved.source_files,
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

pub(crate) fn export_adapters(
    bindings: &Prepared,
    program: &check::Program,
    project: &project::Project,
) -> Result<String, crate::diagnostics::Failure> {
    let mut source = String::from("#include <stdint.h>\n#include <stdbool.h>\n");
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
            .map(|(_, ty)| ty.name())
            .collect::<Vec<_>>();
        if actual != export.parameters || function.result.name() != export.result {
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
                        function.result.name()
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
        let params = export
            .parameters
            .iter()
            .enumerate()
            .map(|(index, ty)| format!("{} p{index}", c_type(ty)))
            .collect::<Vec<_>>()
            .join(", ");
        let args = (0..export.parameters.len())
            .map(|index| format!("p{index}"))
            .collect::<Vec<_>>()
            .join(", ");
        source.push_str(&format!(
            "extern {} {}({params});\n",
            c_type(&export.result),
            function.symbol
        ));
        source.push_str(&format!(
            "{} {}({params}) {{ ",
            c_type(&export.result),
            export.c_name
        ));
        if export.result != "void" {
            source.push_str("return ");
        }
        source.push_str(&format!("{}({args}); }}\n", function.symbol));
    }
    Ok(source)
}

impl Prepared {
    fn wit_location(&self, name: &str) -> (&str, &str, usize) {
        for (path, contents) in &self.source_files {
            if let Some(offset) = contents.find(&format!("{name}:")) {
                return (path, contents, offset);
            }
        }
        let (path, contents) = &self.source_files[0];
        (path, contents, 0)
    }
}

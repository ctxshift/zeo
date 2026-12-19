use super::source::module_key;
use super::{CBackends, Project, Source};
use crate::c_import::DeclarationKind;
use crate::cpp_import::{
    Declaration, ExceptionMapping, ExceptionMessage, ExceptionPolicy, ValueType,
};
use crate::diagnostics::Failure;
use crate::syntax::{self, Diagnostic};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

impl Project {
    pub(super) fn load_c_import(
        &mut self,
        root: &Path,
        graph: Option<&crate::packages::Graph>,
        package: &str,
        file: usize,
        import: &syntax::CImport,
    ) -> Result<(), Failure> {
        let source = &self.sources[file];
        let package_root = graph.map_or(root, |graph| graph.packages[package].directory.as_path());
        let settings =
            graph.and_then(|graph| graph.packages[package].manifest.c_options(package_root));
        let header_name = syntax::decode_utf8_string(&import.header, "C header")
            .map_err(|error| source.diagnostic(error.code("E0205")))?;
        let header = crate::c_import::resolve_header(
            package_root,
            &source.path,
            &header_name,
            settings
                .as_ref()
                .map_or(&[][..], |c| c.include_dirs.as_slice()),
        )
        .map_err(|error| {
            source.diagnostic(Diagnostic::new(import.header.offset, error).code("E0205"))
        })?;
        let args = settings.map_or_else(Vec::new, |c| c.import_args());
        let mut imported = BTreeMap::new();
        for selection in &import.selections {
            let name = selection.alias.as_ref().unwrap_or(&selection.name);
            if imported
                .insert(name.text.as_str(), selection.name.offset)
                .is_some()
            {
                return Err(source.diagnostic(
                    Diagnostic::new(
                        selection.name.offset,
                        format!("duplicate C import name '{}'", name.text),
                    )
                    .code("E0202"),
                ));
            }
        }
        let declarations =
            crate::c_import::inspect(&header, &import.selections, &args).map_err(|error| {
                let offset = import
                    .selections
                    .iter()
                    .find(|selection| {
                        error.starts_with(&format!("selection '{}':", selection.name.text))
                    })
                    .map_or(import.alias.offset, |selection| selection.name.offset);
                source.diagnostic(
                    Diagnostic::new(offset, format!("C import failed: {error}")).code("E0205"),
                )
            })?;
        let mut generated = String::new();
        let mut symbols = BTreeMap::new();
        let mut pointer_sentinels = BTreeMap::new();
        let mut origins = BTreeMap::new();
        let mut import_labels = BTreeMap::new();
        for declaration in declarations {
            let name = declaration.name;
            let offset = imported
                .get(name.as_str())
                .copied()
                .unwrap_or(import.alias.offset);
            import_labels.insert(generated.len(), source.label(offset, ""));
            match declaration.kind {
                DeclarationKind::Function {
                    symbol,
                    result,
                    parameters,
                } => {
                    let parameters = parameters
                        .into_iter()
                        .map(|(name, ty)| format!("{name}: {ty}"))
                        .collect::<Vec<_>>();
                    let _ = writeln!(
                        generated,
                        "pub extern C fn {name}({}) -> {result};",
                        parameters.join(", "),
                    );
                    symbols.insert(name.clone(), symbol);
                }
                DeclarationKind::Constant { ty, value } => {
                    let _ = writeln!(generated, "pub const {name}: {ty} = {value};");
                }
                DeclarationKind::PointerSentinel { ty, address } => {
                    let _ = writeln!(generated, "pub const {name}: {ty} = {address};");
                    pointer_sentinels.insert(name.clone(), address);
                }
                DeclarationKind::ValueStruct(fields) => {
                    let _ = writeln!(generated, "pub repr(C) struct {name} {{");
                    for (field, ty) in fields {
                        let _ = writeln!(generated, "    pub {field}: {ty},");
                    }
                    let _ = writeln!(generated, "}}");
                }
            }
            origins.insert(name, declaration.location);
        }
        let (mut unit, errors) = syntax::parse_recover(&generated);
        if let Some(error) = errors.first() {
            return Err(source.diagnostic(
                Diagnostic::new(
                    import.alias.offset,
                    format!("generated C interface is invalid: {}", error.message),
                )
                .code("E0205"),
            ));
        }
        for function in &mut unit.functions {
            function.link_name = symbols.get(&function.name.text).cloned();
        }
        for constant in &mut unit.constants {
            constant.pointer_sentinel = pointer_sentinels.get(&constant.name.text).copied();
        }
        let key = module_key(
            package,
            &format!(
                "c_{}",
                &crate::fingerprint::bytes(
                    format!("{}\0{}", source.logical, import.alias.offset).as_bytes()
                )[..24]
            ),
        );
        let generated_file = self.sources.len();
        for (name, origin) in origins {
            self.cpp_origins.insert((generated_file, name), origin);
        }
        self.sources.push(Source {
            editable: false,
            wit_generated: false,
            cpp_generated: false,
            import_labels,
            c_backends: CBackends::default(),
            path: source.path.with_extension("c-generated.zeo"),
            line_mapping_path: source
                .line_mapping_path
                .as_ref()
                .map(|path| path.with_extension("c-generated.zeo")),
            logical: format!("{key}/generated.zeo"),
            module: key.clone(),
            text: generated,
            unit,
            imports: BTreeMap::new(),
        });
        self.modules.insert(key.clone(), vec![generated_file]);
        self.sources[file]
            .imports
            .insert(import.alias.text.clone(), key.clone());
        self.sources[file].unit.imports.push(syntax::Import {
            path: syntax::Token {
                text: key,
                offset: import.alias.offset,
                end: import.alias.end,
            },
            alias: import.alias.clone(),
        });
        Ok(())
    }

    pub(super) fn load_cpp_import(
        &mut self,
        root: &Path,
        graph: Option<&crate::packages::Graph>,
        package: &str,
        file: usize,
        import: &syntax::CppImport,
        cpp_cache: Option<&Path>,
    ) -> Result<(), Failure> {
        let source = &self.sources[file];
        let exceptions = cpp_exception_policy(source, import)?;
        let cpp = graph.and_then(|graph| graph.packages[package].manifest.cpp.as_ref());
        let package_root = graph.map_or(root, |graph| graph.packages[package].directory.as_path());
        let header_name = syntax::decode_utf8_string(&import.header, "C++ header")
            .map_err(|error| source.diagnostic(error.code("E0205")))?;
        let header = crate::cpp_import::resolve_header(
            package_root,
            &source.path,
            &header_name,
            cpp.map_or(&[][..], |settings| settings.include_dirs.as_slice()),
        )
        .and_then(|path| crate::cpp_import::canonical_key(&path))
        .map_err(|error| {
            source.diagnostic(Diagnostic::new(import.header.offset, error).code("E0205"))
        })?;
        let mut args = vec![format!(
            "-std={}",
            cpp.map_or("c++17", |settings| settings.language_standard.as_str())
        )];
        if let Some(cpp) = cpp {
            args.extend(
                cpp.include_dirs
                    .iter()
                    .map(|directory| format!("-I{}", package_root.join(directory).display())),
            );
            args.extend(
                cpp.defines
                    .iter()
                    .map(|(name, value)| format!("-D{name}={value}")),
            );
        }
        let inferred = import.selections.is_empty();
        let (usage_tokens, usages) = if inferred {
            let tokens = syntax::lex(&source.text).map_err(|error| source.diagnostic(error))?;
            tokens
                .windows(3)
                .enumerate()
                .filter(|(_, tokens)| {
                    tokens[0].text == import.alias.text
                        && tokens[1].text == "."
                        && !source.is_law_offset(tokens[0].offset)
                })
                .filter(|(_, tokens)| {
                    !(tokens[2].text == "CppExceptionMessage"
                        && exceptions.message == ExceptionMessage::Capture)
                })
                .map(|(index, usage)| {
                    let after = tokens.get(index + 3).map(|token| token.text.as_str());
                    let member = match after {
                        Some(".") => tokens.get(index + 4).map(|token| token.text.clone()),
                        _ => None,
                    };
                    (
                        usage[2].clone(),
                        crate::cpp_import::Usage {
                            name: usage[2].text.clone(),
                            member,
                            called: after == Some("("),
                        },
                    )
                })
                .unzip::<_, _, Vec<_>, Vec<_>>()
        } else {
            (Vec::new(), Vec::new())
        };
        for members in import
            .selections
            .iter()
            .filter_map(|selection| selection.members.as_ref())
        {
            let mut names = BTreeSet::new();
            let mut overload_names = BTreeSet::new();
            for member in members {
                if member.signature.is_none() && !names.insert(&member.name.text) {
                    return Err(source.diagnostic(
                        Diagnostic::new(
                            member.name.offset,
                            format!("duplicate C++ member selection '{}'", member.name.text),
                        )
                        .end(member.name.end)
                        .code("E0202"),
                    ));
                }
                if member.signature.is_some() {
                    let token = member.alias.as_ref().unwrap_or(&member.name);
                    if !overload_names.insert((&member.name.text, &token.text)) {
                        return Err(source.diagnostic(
                            Diagnostic::new(
                                token.offset,
                                format!("duplicate C++ member name '{}'", token.text),
                            )
                            .end(token.end)
                            .code("E0202"),
                        ));
                    }
                }
            }
        }
        let requests = import
            .selections
            .iter()
            .map(|selection| crate::cpp_import::SelectionRequest {
                name: selection.name.text.clone(),
                alias: selection.alias.as_ref().map(|alias| alias.text.clone()),
                macro_constant: selection.macro_constant,
                value_struct: selection.value_struct,
                signature: selection.signature.clone(),
                members: selection.members.as_ref().map(|members| {
                    members
                        .iter()
                        .map(|member| crate::cpp_import::MemberRequest {
                            name: member.name.text.clone(),
                            alias: member.alias.as_ref().map(|alias| alias.text.clone()),
                            signature: member.signature.clone(),
                        })
                        .collect()
                }),
            })
            .collect::<Vec<_>>();
        let requests = if inferred {
            crate::cpp_import::Requests::Inferred(&usages)
        } else {
            crate::cpp_import::Requests::Explicit(&requests)
        };
        let exception_types = import
            .exception_mappings
            .iter()
            .map(|mapping| mapping.cpp_type.text.as_str())
            .collect::<Vec<_>>();
        let inspected = crate::cpp_import::inspect_import(
            &header,
            requests,
            &exception_types,
            &args,
            cpp_cache,
        )
        .map_err(|error| {
            if let Some(mapping) = import.exception_mappings.iter().find(|mapping| {
                error.starts_with(&format!("exception mapping '{}':", mapping.cpp_type.text))
            }) {
                return source.diagnostic(
                    Diagnostic::new(mapping.cpp_type.offset, error)
                        .end(mapping.cpp_type.end)
                        .code("E0205"),
                );
            }
            let offset = import
                .selections
                .iter()
                .find(|selection| {
                    error.starts_with(&format!(
                        "selection '{}':",
                        if selection.macro_constant {
                            format!("macro {}", selection.name.text)
                        } else if selection.value_struct {
                            selection.alias.as_ref().map_or_else(
                                || format!("value {}", selection.name.text),
                                |alias| format!("value {} as {}", selection.name.text, alias.text),
                            )
                        } else {
                            crate::cpp_import::selection_display(
                                &selection.name.text,
                                selection.signature.as_ref(),
                                selection.alias.as_ref().map(|alias| alias.text.as_str()),
                            )
                        }
                    ))
                })
                .map_or(import.alias.offset, |selection| {
                    selection
                        .members
                        .as_deref()
                        .unwrap_or_default()
                        .iter()
                        .find(|member| {
                            let display = crate::cpp_import::selection_display(
                                &member.name.text,
                                member.signature.as_ref(),
                                member.alias.as_ref().map(|alias| alias.text.as_str()),
                            );
                            error.contains(&format!("member '{display}':"))
                        })
                        .map_or(selection.name.offset, |member| member.name.offset)
                });
            source.diagnostic(
                Diagnostic::new(offset, format!("C++ import failed: {error}")).code("E0205"),
            )
        })?;
        let selections = if inferred {
            inspected
                .names
                .iter()
                .map(|name| {
                    let (macro_constant, name) = name
                        .strip_prefix("macro ")
                        .map_or((false, name.as_str()), |name| (true, name));
                    let leaf = name.rsplit("::").next().unwrap_or(name);
                    let token = usage_tokens
                        .iter()
                        .find(|token| {
                            token.text == leaf || token.text.starts_with(&format!("{leaf}_"))
                        })
                        .cloned()
                        .unwrap_or_else(|| import.alias.clone());
                    syntax::CppSelection {
                        name: syntax::Token {
                            text: name.to_owned(),
                            ..token
                        },
                        alias: None,
                        macro_constant,
                        value_struct: false,
                        signature: None,
                        members: None,
                    }
                })
                .collect::<Vec<_>>()
        } else {
            import.selections.clone()
        };
        for mapping in &import.exception_mappings {
            if let Some(origin) = inspected.exception_origins.get(&mapping.cpp_type.text) {
                self.cpp_exception_origins
                    .insert((file, mapping.cpp_type.offset), origin.clone());
            }
        }
        let declarations = inspected.declarations;
        let import_digest = inspected.identity;
        let class_name = |selection: &syntax::CppSelection| {
            selection.alias.as_ref().map_or_else(
                || crate::cpp_import::default_type_name(&selection.name.text),
                |alias| alias.text.clone(),
            )
        };
        let class_names = selections
            .iter()
            .zip(&declarations)
            .filter(|(_, declaration)| {
                matches!(declaration, crate::cpp_import::Declaration::Class(_))
            })
            .map(|(selection, _)| (selection.name.text.clone(), class_name(selection)))
            .collect::<BTreeMap<_, _>>();
        let needs_intrinsic = exceptions.message == ExceptionMessage::Capture
            || declarations.iter().any(|declaration| {
                matches!(declaration, Declaration::Class(class) if class.owned)
                    || crate::cpp_import::declaration_types(declaration)
                        .iter()
                        .any(|(ty, parameter)| {
                            matches!(ty, ValueType::String(_))
                                || *parameter && matches!(ty, ValueType::StringView { .. })
                        })
            });
        let explicit_records = declarations
            .iter()
            .filter_map(|decl| match decl {
                Declaration::ValueStruct(record) => Some(record.key.clone()),
                _ => None,
            })
            .collect::<BTreeSet<_>>();
        let mut emitted_records = BTreeSet::new();
        let mut has_string_view = false;
        let mut has_owned_string = false;
        let mut generated = if needs_intrinsic {
            "use intrinsic;\n".to_owned()
        } else {
            String::new()
        };
        let mut symbols = BTreeMap::new();
        let mut imported_names = BTreeMap::new();
        let mut unsafe_wrappers = BTreeSet::new();
        let mut emitted_raw = BTreeSet::new();
        let mut has_cpp_error = false;
        let mut bindings = Vec::new();
        let mut origin_names = BTreeMap::new();
        let mut selections_by_export = BTreeMap::new();
        let mut method_errors = BTreeMap::new();
        for (selection, declaration) in selections.iter().zip(declarations) {
            let token = selection.alias.as_ref().unwrap_or(&selection.name);
            let mut records = Vec::new();
            if let Declaration::ValueStruct(record) = &declaration {
                records.push((record, true));
            }
            for (ty, parameter) in crate::cpp_import::declaration_types(&declaration) {
                match ty {
                    ValueType::ValueStruct { definition, .. } => records.push((definition, false)),
                    ValueType::StringView { .. } if !parameter && !has_string_view => {
                        record_cpp_export(source, &mut imported_names, "CppStringView", token)?;
                        generated.push_str("pub repr(C) struct CppStringView { pub data: RawPointer, pub len: usize }\n");
                        has_string_view = true;
                    }
                    ValueType::String(_) if !parameter && !has_owned_string => {
                        for name in [
                            "CppString",
                            "CppString_len",
                            "CppString_bytes",
                            "CppString_release",
                        ] {
                            record_cpp_export(source, &mut imported_names, name, token)?;
                        }
                        has_owned_string = true;
                    }
                    _ => {}
                }
            }
            while let Some((record, explicit)) = records.pop() {
                if (!explicit && explicit_records.contains(&record.key))
                    || !emitted_records.insert(record.key.clone())
                {
                    continue;
                }
                record_cpp_export(source, &mut imported_names, &record.zeo_name, token)?;
                crate::cpp_import::render_value_struct(record, &mut generated).map_err(
                    |error| source.diagnostic(Diagnostic::new(token.offset, error).code("E0205")),
                )?;
                if explicit {
                    selections_by_export.insert(record.zeo_name.clone(), token.offset);
                }
                origin_names.insert(record.zeo_name.clone(), record.location.clone());
                records.extend(record.fields.iter().filter_map(|field| match &field.ty {
                    ValueType::ValueStruct { definition, .. } => Some((definition.as_ref(), false)),
                    _ => None,
                }));
            }
            if matches!(declaration, Declaration::ValueStruct(_)) {
                continue;
            }
            if let crate::cpp_import::Declaration::Field(field) = &declaration {
                let owner = class_names.get(&field.class).ok_or_else(|| {
                    source.diagnostic(
                        Diagnostic::new(
                            selection.name.offset,
                            format!("import C++ class '{}' alongside its field", field.class),
                        )
                        .code("E0205"),
                    )
                })?;
                let field_name = selection
                    .alias
                    .as_ref()
                    .map_or(field.name.as_str(), |alias| alias.text.as_str());
                let context = crate::cpp_import::ClassContext {
                    header: &header,
                    cxx_name: &field.class,
                    zeo_name: owner,
                    include_dirs: cpp.map_or_else(Vec::new, |settings| {
                        settings
                            .include_dirs
                            .iter()
                            .map(|directory| package_root.join(directory))
                            .collect()
                    }),
                    standard: cpp.map_or("c++17", |settings| settings.language_standard.as_str()),
                    defines: cpp.map_or_else(BTreeMap::new, |settings| settings.defines.clone()),
                    import_digest: &import_digest,
                    exceptions: &exceptions,
                };
                let rendered =
                    crate::cpp_import::render_field(field, &context, field_name, &mut emitted_raw)
                        .map_err(|error| {
                            source.diagnostic(
                                Diagnostic::new(selection.name.offset, error).code("E0205"),
                            )
                        })?;
                generated.push_str(&rendered.source);
                symbols.extend(rendered.symbols);
                unsafe_wrappers.extend(rendered.unsafe_wrappers);
                for export in rendered.exports {
                    record_cpp_export(source, &mut imported_names, &export.name, token)?;
                    selections_by_export.insert(export.name.clone(), token.offset);
                    origin_names.insert(export.name, export.location);
                }
                bindings.extend(rendered.bindings);
                continue;
            }
            if let crate::cpp_import::Declaration::Constant(constant) = &declaration {
                let name = selection.alias.as_ref().map_or_else(
                    || selection.name.text.rsplit("::").next().unwrap().to_owned(),
                    |alias| alias.text.clone(),
                );
                record_cpp_export(source, &mut imported_names, &name, token)?;
                let ty = crate::cpp_import::zeo_type(&constant.ty).map_err(|error| {
                    source.diagnostic(Diagnostic::new(selection.name.offset, error).code("E0205"))
                })?;
                let _ = writeln!(generated, "pub const {name}: {ty} = {};", constant.value);
                selections_by_export.insert(name.clone(), token.offset);
                origin_names.insert(name, constant.location.clone());
                continue;
            }
            let crate::cpp_import::Declaration::Functions(functions) = declaration else {
                let crate::cpp_import::Declaration::Class(class) = declaration else {
                    unreachable!()
                };
                let name = class_name(selection);
                let context = crate::cpp_import::ClassContext {
                    header: &header,
                    cxx_name: &selection.name.text,
                    zeo_name: &name,
                    include_dirs: cpp.map_or_else(Vec::new, |settings| {
                        settings
                            .include_dirs
                            .iter()
                            .map(|directory| package_root.join(directory))
                            .collect()
                    }),
                    standard: cpp.map_or("c++17", |settings| settings.language_standard.as_str()),
                    defines: cpp.map_or_else(BTreeMap::new, |settings| settings.defines.clone()),
                    import_digest: &import_digest,
                    exceptions: &exceptions,
                };
                let rendered = crate::cpp_import::render_class(&class, &context, &mut emitted_raw)
                    .map_err(|error| {
                        source
                            .diagnostic(Diagnostic::new(selection.name.offset, error).code("E0205"))
                    })?;
                let mut exports = rendered
                    .exports
                    .into_iter()
                    .map(|export| {
                        let member = export.member.as_ref().and_then(|(name, alias)| {
                            selection.members.as_ref()?.iter().find(|member| {
                                member.name.text == *name
                                    && (member.alias.as_ref().map(|token| &token.text)
                                        == alias.as_ref()
                                        || alias.is_none()
                                            && member
                                                .alias
                                                .as_ref()
                                                .is_some_and(|token| token.text == *name))
                            })
                        });
                        (member, export)
                    })
                    .collect::<Vec<_>>();
                let member_token = |member: &syntax::CppMemberSelection| {
                    member.alias.as_ref().unwrap_or(&member.name).clone()
                };
                exports.sort_by_key(|(member, _)| {
                    member.map_or(token.offset, |member| member_token(member).offset)
                });
                for (member, export) in exports {
                    let origin = member.map_or_else(|| token.clone(), member_token);
                    record_cpp_export(source, &mut imported_names, &export.name, &origin)?;
                    if member.is_some() || export.name == name {
                        selections_by_export.insert(export.name.clone(), origin.offset);
                    }
                    origin_names.insert(export.name, export.location);
                }
                if rendered.needs_error && !has_cpp_error {
                    record_cpp_exception_exports(
                        source,
                        &mut imported_names,
                        token,
                        &exceptions,
                        &mut generated,
                    )?;
                    has_cpp_error = true;
                }
                generated.push_str(&rendered.source);
                symbols.extend(rendered.symbols);
                unsafe_wrappers.extend(rendered.unsafe_wrappers);
                for (member, error) in class.unavailable_methods {
                    method_errors.insert((name.clone(), member), error);
                }
                bindings.extend(rendered.bindings);
                continue;
            };
            if functions.len() != 1 {
                return Err(source.diagnostic(
                    Diagnostic::new(
                        selection.name.offset,
                        "C++ overloads need explicit binding support",
                    )
                    .code("E0205"),
                ));
            }
            let function = functions.into_iter().next().expect("one function");
            let name = class_name(selection);
            record_cpp_export(source, &mut imported_names, &name, token)?;
            let context = crate::cpp_import::ClassContext {
                header: &header,
                cxx_name: &selection.name.text,
                zeo_name: &name,
                include_dirs: cpp.map_or_else(Vec::new, |settings| {
                    settings
                        .include_dirs
                        .iter()
                        .map(|directory| package_root.join(directory))
                        .collect()
                }),
                standard: cpp.map_or("c++17", |settings| settings.language_standard.as_str()),
                defines: cpp.map_or_else(BTreeMap::new, |settings| settings.defines.clone()),
                import_digest: &import_digest,
                exceptions: &exceptions,
            };
            selections_by_export.insert(name.clone(), token.offset);
            origin_names.insert(name.clone(), function.location.clone());
            let rendered = crate::cpp_import::render_function(function, &context, &mut emitted_raw)
                .map_err(|error| {
                    source.diagnostic(Diagnostic::new(token.offset, error).code("E0205"))
                })?;
            if rendered.needs_error && !has_cpp_error {
                record_cpp_exception_exports(
                    source,
                    &mut imported_names,
                    token,
                    &exceptions,
                    &mut generated,
                )?;
                has_cpp_error = true;
            }
            generated.push_str(&rendered.source);
            symbols.extend(rendered.symbols);
            unsafe_wrappers.extend(rendered.unsafe_wrappers);
            bindings.extend(rendered.bindings);
        }
        if has_owned_string {
            let binding = bindings
                .iter()
                .find(|binding| matches!(binding.function.result, ValueType::String(_)))
                .expect("owned string result has a binding");
            for name in [
                "CppString",
                "CppString_len",
                "CppString_bytes",
                "CppString_release",
            ] {
                origin_names.insert(name.into(), binding.function.location.clone());
            }
            let (helpers, helper_bindings) =
                crate::cpp_import::render_string(binding, &mut generated);
            symbols.extend(helpers);
            bindings.extend(helper_bindings);
        }
        if let Some(binding) = bindings
            .iter()
            .find(|binding| matches!(binding.function.result, ValueType::StringView { .. }))
        {
            origin_names.insert("CppStringView".into(), binding.function.location.clone());
        }
        let (mut unit, errors) = syntax::parse_recover(&generated);
        if let Some(error) = errors.first() {
            return Err(source.diagnostic(
                Diagnostic::new(
                    import.alias.offset,
                    format!("generated C++ interface is invalid: {}", error.message),
                )
                .code("E0205"),
            ));
        }
        for function in &mut unit.functions {
            function.link_name = symbols.get(&function.name.text).cloned();
            function.unsafe_call = unsafe_wrappers.contains(&function.name.text);
        }
        let key = module_key(
            package,
            &format!(
                "cpp_{}",
                &crate::fingerprint::bytes(
                    format!("{}\0{}", source.path.display(), import.alias.offset).as_bytes()
                )[..24]
            ),
        );
        let generated_file = self.sources.len();
        for ((class, method), error) in method_errors {
            self.cpp_method_errors
                .insert((generated_file, class, method), error);
        }
        if !inferred {
            for (name, offset) in selections_by_export {
                self.cpp_selections
                    .entry((file, offset))
                    .or_default()
                    .push((generated_file, name));
            }
        }
        for (name, origin) in origin_names {
            self.cpp_origins.insert((generated_file, name), origin);
        }
        self.sources.push(Source {
            editable: false,
            wit_generated: false,
            cpp_generated: true,
            import_labels: BTreeMap::from([(0, source.label(import.alias.offset, ""))]),
            c_backends: CBackends::default(),
            path: source.path.with_extension("cpp-generated.zeo"),
            line_mapping_path: None,
            logical: format!("{key}/generated.zeo"),
            module: key.clone(),
            text: generated,
            unit,
            imports: if needs_intrinsic {
                BTreeMap::from([("intrinsic".into(), "builtin:intrinsic".into())])
            } else {
                BTreeMap::new()
            },
        });
        self.modules.insert(key.clone(), vec![generated_file]);
        self.sources[file]
            .imports
            .insert(import.alias.text.clone(), key.clone());
        self.sources[file].unit.imports.push(syntax::Import {
            path: syntax::Token {
                text: key,
                offset: import.alias.offset,
                end: import.alias.end,
            },
            alias: import.alias.clone(),
        });
        self.cpp_bindings.extend(bindings);
        Ok(())
    }
}

fn cpp_exception_policy(
    source: &Source,
    import: &syntax::CppImport,
) -> Result<ExceptionPolicy, Failure> {
    let mut variants = BTreeSet::new();
    let mut types = BTreeSet::new();
    let mut mappings = Vec::new();
    for mapping in &import.exception_mappings {
        let variant = &mapping.variant;
        let ty = &mapping.cpp_type;
        if ExceptionPolicy::reserved_variant(&variant.text) || !variants.insert(&variant.text) {
            return Err(source.diagnostic(
                Diagnostic::new(
                    variant.offset,
                    format!("duplicate C++ error variant '{}'", variant.text),
                )
                .end(variant.end)
                .code("E0202"),
            ));
        }
        if !types.insert(&ty.text) {
            return Err(source.diagnostic(
                Diagnostic::new(
                    ty.offset,
                    format!("duplicate C++ exception mapping '{}'", ty.text),
                )
                .end(ty.end)
                .code("E0202"),
            ));
        }
        mappings.push(ExceptionMapping {
            cpp_type: format!("::{}", ty.text),
            variant: variant.text.clone(),
        });
    }
    Ok(ExceptionPolicy {
        mappings,
        message: if import.capture_what.is_some() {
            ExceptionMessage::Capture
        } else {
            ExceptionMessage::Omit
        },
    })
}

fn record_cpp_exception_exports(
    source: &Source,
    exports: &mut BTreeMap<String, usize>,
    token: &syntax::Token,
    policy: &ExceptionPolicy,
    generated: &mut String,
) -> Result<(), Failure> {
    record_cpp_export(source, exports, "CppError", token)?;
    if policy.message == ExceptionMessage::Capture {
        record_cpp_export(source, exports, "CppExceptionMessage", token)?;
    }
    crate::cpp_import::render_exception_types(generated, policy);
    Ok(())
}

fn record_cpp_export(
    source: &Source,
    exports: &mut BTreeMap<String, usize>,
    name: &str,
    token: &syntax::Token,
) -> Result<(), Failure> {
    if exports.insert(name.to_owned(), token.offset).is_some() {
        return Err(source.diagnostic(
            Diagnostic::new(token.offset, format!("duplicate C++ import name '{name}'"))
                .end(token.end)
                .code("E0202"),
        ));
    }
    Ok(())
}

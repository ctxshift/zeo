use super::resolve::{
    Declaration, lookup_declaration, specialize_fields, specialize_payload, specialize_type,
};
use super::{Definition, EnumerationKind, Field, InstanceArg, Key, Shape, Types, Variant};
use crate::check::Type;
use crate::project::Project;
use crate::symbols::SymbolKind;
use crate::syntax::{Diagnostic, Result, Token, TypeExpr, TypeKind, Visibility};
use sha2::{Digest, Sha256};

impl Types {
    pub(crate) fn named_instantiated_with(
        &mut self,
        project: &Project,
        file: usize,
        token: &Token,
        arguments: Option<&[TypeExpr]>,
        extra_types: &[(&str, Type)],
    ) -> Result<Type> {
        let (candidates, inaccessible) = lookup_declaration(project, file, token);
        let name = token
            .text
            .rsplit_once('.')
            .map_or(token.text.as_str(), |(_, n)| n);
        let [(record_file, record)] = candidates.as_slice() else {
            if candidates.is_empty()
                && let Some((other_file, declaration)) = inaccessible
            {
                return Err(Diagnostic::new(
                    token.offset,
                    format!(
                        "type '{}' is not visible: put its unit test in the defining file or its paired _test.zeo file, or expose a public API for integration tests",
                        token.text
                    ),
                )
                .end(token.end)
                .related(project.sources[other_file].label(
                    declaration.name().offset,
                    "private type declared here",
                )));
            }
            return Err(Diagnostic::new(
                token.offset,
                format!(
                    "unsupported type '{}': unknown, duplicate, or inaccessible declaration",
                    token.text
                ),
            )
            .end(token.end));
        };
        let owner = &project.sources[*record_file];
        let lifetime_params = record.lifetimes();
        let parameters = record.generics();
        let all_arguments = arguments.unwrap_or(&[]);
        let leading_lifetimes = all_arguments
            .iter()
            .take_while(|arg| {
                matches!(arg.kind, TypeKind::Name) && arg.token.text.starts_with('\'')
            })
            .count();
        if leading_lifetimes != 0 && leading_lifetimes != lifetime_params.len() {
            return Err(Diagnostic::new(
                token.offset,
                format!(
                    "type '{}' expects {} lifetime arguments",
                    name,
                    lifetime_params.len()
                ),
            ));
        }
        let rest_arguments = &all_arguments[leading_lifetimes..];
        if parameters.len() != rest_arguments.len() {
            return Err(Diagnostic::new(
                token.offset,
                format!(
                    "type '{}' expects {} type arguments",
                    name,
                    parameters.len()
                ),
            ));
        }
        let lifetime_bindings: Vec<(&str, &str)> = if leading_lifetimes == lifetime_params.len() {
            lifetime_params
                .iter()
                .zip(&all_arguments[..leading_lifetimes])
                .map(|(param, arg)| (param.text.as_str(), arg.token.text.as_str()))
                .collect()
        } else {
            Vec::new()
        };
        let instance_lifetimes: Vec<String> = if leading_lifetimes == lifetime_params.len() {
            all_arguments[..leading_lifetimes]
                .iter()
                .map(|arg| arg.token.text.clone())
                .collect()
        } else {
            Vec::new()
        };
        let mut type_bindings: Vec<(&str, Type)> = extra_types.to_vec();
        let mut owned_values: Vec<(&str, String)> = Vec::new();
        let mut instance_args: Vec<InstanceArg> = Vec::new();
        for (parameter, argument) in parameters.iter().zip(rest_arguments) {
            match parameter {
                crate::syntax::GenericParameter::Type(param_name, _) => {
                    let ty = self.resolve(project, file, argument)?;
                    type_bindings.push((param_name.text.as_str(), ty));
                    instance_args.push(InstanceArg::Type(ty));
                }
                crate::syntax::GenericParameter::Value(param_name, param_ty_expr) => {
                    let param_ty_expr = specialize_type(param_ty_expr, &type_bindings, &[], &[]);
                    let expected_ty = self.resolve(project, *record_file, &param_ty_expr)?;
                    let value =
                        Self::resolve_comptime_type_arg(project, file, argument, expected_ty)?;
                    owned_values.push((param_name.text.as_str(), value.clone()));
                    instance_args.push(InstanceArg::Value(value));
                }
            }
        }
        let value_bindings: Vec<(&str, &str)> = owned_values
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        if project.symbols.is_some() {
            let kind = match record {
                Declaration::Record(_) => crate::symbols::SymbolKind::Record,
                Declaration::Enumeration(_) => crate::symbols::SymbolKind::Enumeration,
            };
            project.record_symbol(
                file,
                token,
                (*record_file, record.name()),
                kind,
                record.name().text.clone(),
            );
        }
        let identity = if record.visibility() == Visibility::Private {
            &owner.logical
        } else {
            &owner.module
        };
        let key = if instance_args.is_empty() {
            Key::from_hash(Sha256::digest(format!("record\0{identity}\0{name}").as_bytes()).into())
        } else {
            Key::from_hash(
                Sha256::digest(serde_json::to_vec(&(identity, name, &instance_args)).unwrap())
                    .into(),
            )
        };
        if !instance_args.is_empty() || !record.lifetimes().is_empty() {
            self.instantiated_from.insert(
                key.c_name(),
                (
                    *record_file,
                    record.name().text.clone(),
                    instance_lifetimes,
                    instance_args,
                ),
            );
        }
        if self.resolving.contains(&key) {
            return Err(
                Diagnostic::new(token.offset, "recursive value type has no finite layout")
                    .end(token.end),
            );
        }
        if !self.definitions.iter().any(|d| d.key == key) {
            self.resolving.push(key);
            let result = (|| match record {
                Declaration::Record(record) => {
                    let fields = specialize_fields(
                        &record.fields,
                        &type_bindings,
                        &value_bindings,
                        &lifetime_bindings,
                    );
                    let mut shape = self.record_shape(project, *record_file, &fields)?;
                    if let Shape::Record {
                        resource,
                        local,
                        tuple,
                        ..
                    } = &mut shape
                    {
                        *resource = record.resource;
                        *local = record.local;
                        *tuple = record.tuple;
                    }
                    Ok(shape)
                }
                Declaration::Enumeration(enumeration) => {
                    let mut variants: Vec<Variant> = Vec::new();
                    for (name, payload) in &enumeration.variants {
                        let payload = specialize_payload(
                            payload,
                            &type_bindings,
                            &value_bindings,
                            &lifetime_bindings,
                        );
                        if variants.iter().any(|v| v.name == name.text) {
                            return Err(Diagnostic::new(name.offset, "duplicate enum variant"));
                        }
                        let payload = match &payload {
                            crate::syntax::Payload::Unit => None,
                            crate::syntax::Payload::Tuple(elements) => {
                                if elements.is_empty() {
                                    return Err(Diagnostic::new(
                                        name.offset,
                                        "tuple variant needs at least one payload type",
                                    ));
                                }
                                let elements = elements
                                    .iter()
                                    .map(|e| self.resolve(project, *record_file, e))
                                    .collect::<Result<_>>()?;
                                Some(self.variant_tuple(elements, name)?)
                            }
                            crate::syntax::Payload::Record(fields) => {
                                let shape = self.record_shape(project, *record_file, fields)?;
                                Some(
                                    self.insert(
                                        format!(
                                            "variant\0{identity}\0{}\0{}\0{:?}",
                                            enumeration.name.text,
                                            name.text,
                                            key.raw()
                                        )
                                        .as_bytes(),
                                        shape,
                                    ),
                                )
                            }
                        };
                        variants.push(Variant {
                            name: name.text.clone(),
                            payload,
                        });
                    }
                    if variants.is_empty() {
                        return Err(Diagnostic::new(
                            enumeration.name.offset,
                            "empty enums are not supported in this slice",
                        ));
                    }
                    Ok(Shape::Enumeration {
                        kind: EnumerationKind::Declared,
                        variants,
                    })
                }
            })();
            self.resolving.pop();
            self.definitions.push(Definition {
                representation: match record {
                    Declaration::Record(record) => record.representation,
                    Declaration::Enumeration(_) => None,
                },
                key,
                name: format!("{identity}::{name}"),
                shape: result?,
            });
        }
        Ok(Type::Aggregate(key))
    }

    fn record_shape(
        &mut self,
        project: &Project,
        file: usize,
        fields: &[(Token, TypeExpr, Visibility)],
    ) -> Result<Shape> {
        let mut checked: Vec<Field> = Vec::new();
        for (name, expression, visibility) in fields {
            if checked.iter().any(|f| f.name == name.text) {
                return Err(Diagnostic::new(name.offset, "duplicate record field").end(name.end));
            }
            let ty = self.resolve(project, file, expression)?;
            self.value_type(ty, &expression.token)?;
            if let Some(index) = &project.symbols
                && project.sources[file].text.get(name.offset..name.end) == Some(name.text.as_str())
            {
                index.lock().expect("symbol index lock poisoned").define(
                    project,
                    file,
                    name,
                    crate::symbols::SymbolKind::Field,
                    project.display_type(&self.name(ty)),
                );
            }
            checked.push(Field {
                name: name.text.clone(),
                ty,
                visibility: *visibility,
            });
        }
        Ok(Shape::Record {
            local: false,
            file,
            fields: checked,
            tuple: false,
            resource: false,
        })
    }

    pub fn variant(
        &mut self,
        project: &Project,
        file: usize,
        token: &Token,
        expected: Option<Type>,
    ) -> Result<Option<(Type, usize, Variant)>> {
        let Some((name, variant)) = token.text.rsplit_once('.') else {
            return Ok(None);
        };
        let ty =
            if matches!(name, "Option" | "Result") && Self::builtin_generic(project, file, name) {
                let Some(ty) = expected else {
                    return Ok(None);
                };
                if !matches!(ty, Type::Aggregate(key) if match self.get(key) {
                    Shape::Enumeration { kind: EnumerationKind::Option, .. } => name == "Option",
                    Shape::Enumeration { kind: EnumerationKind::Result, .. } => name == "Result",
                    _ => false,
                }) {
                    return Ok(None);
                }
                ty
            } else {
                let name_token = project.variant_components(file, token).map_or_else(
                    || Token {
                        text: name.into(),
                        ..token.clone()
                    },
                    |(name, _)| name,
                );
                let candidate = self.named(project, file, &name_token);
                let ty = if let Ok(ty) = candidate {
                    ty
                } else if let Some(expected @ Type::Aggregate(key)) = expected {
                    if !self.definitions.iter().any(|definition| {
                        definition.key == key && definition.name.ends_with(&format!("::{name}"))
                    }) {
                        return Ok(None);
                    }
                    expected
                } else {
                    return Ok(None);
                };
                if self.variants(ty, token).is_err() {
                    return Ok(None);
                }
                ty
            };
        let (index, variant) = self
            .variants(ty, token)?
            .iter()
            .enumerate()
            .find(|(_, v)| v.name == variant)
            .ok_or_else(|| Diagnostic::new(token.offset, "unknown enum variant").end(token.end))?;
        Ok(Some((ty, index, variant.clone())))
    }

    pub(crate) fn record_variant_symbol(
        &self,
        project: &Project,
        file: usize,
        token: &Token,
        ty: Type,
        variant: &Variant,
    ) {
        let (Some((name, member)), Type::Aggregate(key)) =
            (project.variant_components(file, token), ty)
        else {
            return;
        };
        let (candidates, _) = lookup_declaration(project, file, &name);
        let [(owner, Declaration::Enumeration(declaration))] = candidates.as_slice() else {
            return;
        };
        let source = &project.sources[*owner];
        let identity = if declaration.visibility == Visibility::Private {
            &source.logical
        } else {
            &source.module
        };
        let definition = format!("{identity}::{}", declaration.name.text);
        if !self
            .definitions
            .iter()
            .any(|item| item.key == key && item.name == definition)
        {
            return;
        }
        let Some((target, _)) = declaration
            .variants
            .iter()
            .find(|(target, _)| target.text == variant.name)
        else {
            return;
        };
        project.record_symbol(
            file,
            &name,
            (*owner, &declaration.name),
            SymbolKind::Enumeration,
            format!("enum {}", declaration.name.text),
        );
        let name = format!("{}.{}", declaration.name.text, target.text);
        let detail = if declaration.generics.is_empty()
            && let Some(Type::Aggregate(payload)) = variant.payload
        {
            let display_type = |ty| project.display_type(&self.name(ty));
            match self.get(payload) {
                Shape::Tuple(elements) => {
                    let elements = elements
                        .iter()
                        .map(|ty| display_type(*ty))
                        .collect::<Vec<_>>();
                    format!("{name}({})", elements.join(", "))
                }
                Shape::Record { fields, .. } => {
                    let fields = fields
                        .iter()
                        .map(|field| format!("{}: {}", field.name, display_type(field.ty)))
                        .collect::<Vec<_>>();
                    format!("{name} {{ {} }}", fields.join(", "))
                }
                _ => name,
            }
        } else {
            name
        };
        project.record_symbol(
            file,
            &member,
            (*owner, target),
            SymbolKind::Enumeration,
            detail,
        );
    }

    pub fn field(
        &self,
        project: &Project,
        file: usize,
        ty: Type,
        token: &Token,
    ) -> Result<(usize, Type)> {
        let Type::Aggregate(key) = ty else {
            return Err(Diagnostic::new(
                token.offset,
                "field access requires a record or tuple",
            ));
        };
        match self.get(key) {
            Shape::Record {
                file: owner,
                fields,
                tuple,
                ..
            } => {
                let (index, field) = fields
                    .iter()
                    .enumerate()
                    .find(|(_, f)| f.name == token.text)
                    .ok_or_else(|| {
                        Diagnostic::new(token.offset, format!("unknown field '{}'", token.text))
                    })?;
                if (*owner != file
                    && field.visibility == Visibility::Private
                    && !crate::project::paired_unit_test(project, file, *owner))
                    || (project.sources[*owner].module != project.sources[file].module
                        && field.visibility != Visibility::Public)
                {
                    let mut diagnostic = Diagnostic::new(
                        token.offset,
                        "field is not visible: put its unit test in the defining file or its paired _test.zeo file, or expose a public API for integration tests",
                    );
                    if let Some(declaration) = self
                        .definitions
                        .iter()
                        .find(|definition| definition.key == key)
                        .and_then(|definition| definition.name.rsplit("::").next())
                        .and_then(|name| {
                            project.sources[*owner]
                                .unit
                                .records
                                .iter()
                                .find(|record| record.name.text == name)
                        })
                        .and_then(|record| {
                            record
                                .fields
                                .iter()
                                .find(|(name, _, _)| name.text == field.name)
                        })
                    {
                        diagnostic = diagnostic.related(
                            project.sources[*owner]
                                .label(declaration.0.offset, "private field declared here"),
                        );
                    }
                    return Err(diagnostic);
                }
                if !*tuple
                    && project.symbols.is_some()
                    && let Some(definition) = self
                        .definitions
                        .iter()
                        .find(|definition| definition.key == key)
                    && let Some(name) = definition.name.rsplit("::").next()
                    && let Some(record) = project.sources[*owner]
                        .unit
                        .records
                        .iter()
                        .find(|record| record.name.text == name)
                    && let Some((target, _, _)) = record
                        .fields
                        .iter()
                        .find(|(target, _, _)| target.text == field.name)
                {
                    if let Some(builder) = project.sources[*owner]
                        .unit
                        .generated_records
                        .iter()
                        .find(|item| item.name.text == record.name.text)
                    {
                        project
                            .symbols
                            .as_ref()
                            .unwrap()
                            .lock()
                            .unwrap()
                            .generated_reference(project, file, token, *owner, &builder.name);
                    } else {
                        project.record_symbol(
                            file,
                            token,
                            (*owner, target),
                            crate::symbols::SymbolKind::Field,
                            project.display_type(&self.name(field.ty)),
                        );
                    }
                }
                Ok((index, field.ty))
            }
            Shape::Tuple(elements) => {
                let index = token
                    .text
                    .parse::<usize>()
                    .ok()
                    .filter(|&i| i < elements.len())
                    .ok_or_else(|| {
                        Diagnostic::new(token.offset, "tuple field index is out of bounds")
                    })?;
                Ok((index, elements[index]))
            }
            _ => Err(Diagnostic::new(
                token.offset,
                "field access requires a record or tuple",
            )),
        }
    }
}

pub fn literal_length(token: &Token, pointer_bits: u8) -> Result<usize> {
    let integer = crate::arithmetic::integer::Integer {
        signed: false,
        bits: pointer_bits,
        index: true,
    };
    crate::check::integer(&token.text, token.offset, integer)?
        .parse()
        .map_err(|_| {
            Diagnostic::new(
                token.offset,
                "array length must be a nonnegative integer literal",
            )
        })
}

mod ast;
mod expr;
mod lexer;
mod parser;

pub use ast::*;
#[cfg(feature = "host")]
pub(crate) use lexer::{MULTI_CHAR_OPERATORS, RESERVED_KEYWORDS, is_identifier};
pub(crate) use lexer::{decode_byte_character, decode_string, lex};

use parser::Parser;

fn reject_non_plain_contracts(function: &Function) -> Result<()> {
    if let Some(clause) = function.contracts.first() {
        return Err(Diagnostic::new(
            clause.keyword.offset,
            "contracts require a plain Zeo function",
        )
        .end(clause.keyword.end));
    }
    Ok(())
}

pub(crate) fn decode_utf8_string(token: &Token, label: &str) -> Result<String> {
    let bytes = decode_string(token)?;
    String::from_utf8(bytes).map_err(|_| {
        Diagnostic::new(token.offset, format!("{label} must be valid UTF-8")).end(token.end)
    })
}

pub(crate) fn parse_recover(source: &str) -> (Unit, Vec<Diagnostic>) {
    let tokens = match lex(source) {
        Ok(tokens) => tokens,
        Err(error) => {
            let (unit, _) = parse_recover(&source[..error.offset]);
            return (unit, vec![error]);
        }
    };
    let mut parser = Parser {
        tokens,
        index: 0,
        allow_struct_literal: true,
        #[cfg(feature = "host")]
        grouped_callee_starts: std::collections::BTreeMap::new(),
        #[cfg(feature = "host")]
        declaration_ranges: std::collections::BTreeMap::new(),
    };
    let mut functions = Vec::new();
    let mut tests = Vec::new();
    let mut laws: Vec<LawDeclaration> = Vec::new();
    let mut constants = Vec::new();
    let mut statics = Vec::new();
    let mut imports = Vec::new();
    let mut cpp_imports = Vec::new();
    let mut c_imports = Vec::new();
    let mut records = Vec::new();
    let mut enumerations = Vec::new();
    let mut interfaces = Vec::new();
    let mut implementations = Vec::new();
    let mut schemas = Vec::new();
    let mut generated_records = Vec::new();
    let mut errors = Vec::new();
    while !parser.at("") {
        let start = parser.index;
        let result = (|| -> Result<()> {
            if parser.at("cpp") {
                cpp_imports.push(parser.cpp_import()?);
                return Ok(());
            }
            if parser.at("c") {
                c_imports.push(parser.c_import()?);
                return Ok(());
            }
            if parser.at("use") {
                parser.take();
                let path = parser.path()?;
                let alias = if parser.at("as") {
                    parser.take();
                    parser.name()?
                } else {
                    Token {
                        text: path
                            .text
                            .rsplit('.')
                            .next()
                            .unwrap_or(path.text.as_str())
                            .into(),
                        offset: parser.tokens[parser.index - 1].offset,
                        end: path.end,
                    }
                };
                parser.expect(";")?;
                imports.push(Import { path, alias });
                return Ok(());
            }
            if parser.at("law") {
                let law = parser.law()?;
                if laws
                    .iter()
                    .any(|earlier| earlier.name.text == law.name.text)
                {
                    return Err(Diagnostic::new(
                        law.name.offset,
                        format!("duplicate law '{}'", law.name.text),
                    )
                    .end(law.name.end));
                }
                laws.push(law);
                return Ok(());
            }
            if parser.at("test") {
                parser.take();
                let label = parser.take();
                if !label.text.starts_with('"') {
                    return Err(Diagnostic::new(label.offset, "test requires a quoted name"));
                }
                let name = decode_utf8_string(&label, "test name")?;
                if name.is_empty() {
                    return Err(Diagnostic::new(label.offset, "test name must not be empty"));
                }
                if name.chars().any(char::is_control) {
                    return Err(Diagnostic::new(
                        label.offset,
                        "test name must not contain control characters",
                    ));
                }
                let mut body = parser.block()?;
                let result_token = Token {
                    text: "Result.Ok".into(),
                    offset: label.offset,
                    end: label.offset,
                };
                body.push(Statement::Return(
                    result_token.clone(),
                    Some(Expression {
                        token: result_token,
                        kind: ExpressionKind::Name,
                    }),
                ));
                parser.record_declaration(start, label.offset);
                tests.push(NamedTest {
                    name,
                    offset: label.offset,
                    function: Function {
                        asynchronous: false,
                        portable: false,
                        inline: false,
                        boundary: None,
                        link_name: None,
                        unsafe_call: false,
                        name: Token {
                            text: "main".into(),
                            offset: label.offset,
                            end: label.end,
                        },
                        visibility: Visibility::Module,
                        parameters: Vec::new(),
                        result: TypeExpr {
                            token: Token {
                                text: "Result".into(),
                                offset: label.offset,
                                end: label.end,
                            },
                            kind: TypeKind::Applied(vec![
                                TypeExpr {
                                    token: Token {
                                        text: "void".into(),
                                        offset: label.offset,
                                        end: label.end,
                                    },
                                    kind: TypeKind::Name,
                                },
                                TypeExpr {
                                    token: Token {
                                        text: "i32".into(),
                                        offset: label.offset,
                                        end: label.end,
                                    },
                                    kind: TypeKind::Name,
                                },
                            ]),
                        },
                        body,
                        lifetimes: Vec::new(),
                        outlives: Vec::new(),
                        generics: Vec::new(),
                        signature_only: false,
                        contracts: Vec::new(),
                        associated_constant: false,
                        methods: Vec::new(),
                        generator: None,
                    },
                });
                return Ok(());
            }
            let visibility = if parser.at("pub") {
                parser.take();
                Visibility::Public
            } else if parser.at("private") {
                parser.take();
                Visibility::Private
            } else {
                Visibility::Module
            };
            if parser.at("const") {
                parser.take();
                let name = parser.name()?;
                parser.expect(":")?;
                let ty = parser.type_expr()?;
                parser.expect("=")?;
                let value = parser.expression(0)?;
                parser.expect(";")?;
                parser.record_declaration(start, name.offset);
                constants.push(Constant {
                    name,
                    visibility,
                    ty,
                    value,
                    pointer_sentinel: None,
                });
                return Ok(());
            }
            if parser.at("static") {
                parser.take();
                let mutable = if parser.at("mut") {
                    parser.take();
                    true
                } else {
                    false
                };
                let name = parser.name()?;
                parser.expect(":")?;
                let result = parser.type_expr()?;
                parser.expect("=")?;
                let value = parser.expression(0)?;
                parser.expect(";")?;
                let initializer = format!("$static_{}", name.text);
                functions.push(Function {
                    asynchronous: false,
                    portable: false,
                    inline: false,
                    boundary: None,
                    link_name: None,
                    unsafe_call: false,
                    name: Token {
                        text: initializer.clone(),
                        ..name.clone()
                    },
                    visibility: Visibility::Private,
                    parameters: Vec::new(),
                    result,
                    body: vec![Statement::Return(name.clone(), Some(value))],
                    lifetimes: Vec::new(),
                    outlives: Vec::new(),
                    generics: Vec::new(),
                    signature_only: false,
                    contracts: Vec::new(),
                    associated_constant: false,
                    methods: Vec::new(),
                    generator: None,
                });
                parser.record_declaration(start, name.offset);
                statics.push(Static {
                    name,
                    mutable,
                    visibility,
                    initializer,
                });
                return Ok(());
            }
            if parser.at("schema") || parser.at("comptime") {
                let schema = parser.take().text == "schema";
                if !schema && parser.at("fn") {
                    let function = parser.function(visibility, false, true)?;
                    parser.record_declaration(start, function.name.offset);
                    functions.push(function);
                    return Ok(());
                }
                if !schema {
                    parser.expect("struct")?;
                }
                let name = parser.name()?;
                parser.expect("=")?;
                let expression = parser.expression(0)?;
                parser.expect(";")?;
                parser.record_declaration(start, name.offset);
                let generator = Generator {
                    name,
                    visibility,
                    expression,
                };
                if schema {
                    schemas.push(generator);
                } else {
                    generated_records.push(generator);
                }
                return Ok(());
            }
            if parser.at("extern") || parser.at("export") {
                let boundary = if parser.take().text == "extern" {
                    Boundary::Import
                } else {
                    Boundary::Export
                };
                parser.expect("C")?;
                let mut function =
                    parser.function(visibility, boundary == Boundary::Import, false)?;
                reject_non_plain_contracts(&function)?;
                if function.inline {
                    return Err(Diagnostic::new(
                        function.name.offset,
                        if boundary == Boundary::Import {
                            "inline cannot be used on extern C declarations"
                        } else {
                            "inline cannot be used on export C declarations"
                        },
                    ));
                }
                if boundary == Boundary::Import && !function.signature_only {
                    return Err(Diagnostic::new(
                        function.name.offset,
                        "extern C declarations require a semicolon, without a body",
                    ));
                }
                if !function.generics.is_empty() {
                    return Err(Diagnostic::new(
                        function.name.offset,
                        "C boundaries cannot have generic parameters",
                    ));
                }
                function.boundary = Some(boundary);
                parser.record_declaration(start, function.name.offset);
                functions.push(function);
                return Ok(());
            }
            let mut representation: Option<Representation> = None;
            let mut derives: Vec<Token> = Vec::new();
            let mut has_derive = false;
            while parser.at("repr") || parser.at("derive") {
                if parser.at("repr") {
                    if representation.is_some() {
                        return Err(Diagnostic::new(
                            parser.tokens[parser.index].offset,
                            "duplicate repr modifier",
                        ));
                    }
                    parser.take();
                    parser.expect("(")?;
                    let parsed = if parser.at("transparent") {
                        parser.take();
                        if parser.at(",") {
                            return Err(Diagnostic::new(
                                parser.tokens[parser.index].offset,
                                "repr(transparent) cannot be combined with other representation options",
                            ));
                        }
                        parser.expect(")")?;
                        Representation {
                            transparent: true,
                            packed: false,
                            alignment: None,
                        }
                    } else if parser.at("C") {
                        parser.take();
                        let mut repr = Representation {
                            transparent: false,
                            packed: false,
                            alignment: None,
                        };
                        while parser.at(",") {
                            parser.take();
                            let option = parser.take();
                            match option.text.as_str() {
                                "packed" if !repr.packed => repr.packed = true,
                                "align" if repr.alignment.is_none() => {
                                    parser.expect("(")?;
                                    let value = parser.take();
                                    let alignment: usize = value.text.parse().map_err(|_| {
                                        Diagnostic::new(
                                            value.offset,
                                            "alignment must be a decimal power of two",
                                        )
                                    })?;
                                    if !alignment.is_power_of_two() || alignment > 8192 {
                                        return Err(Diagnostic::new(
                                            value.offset,
                                            "alignment must be a power of two up to 8192",
                                        ));
                                    }
                                    repr.alignment = Some(alignment);
                                    parser.expect(")")?;
                                }
                                _ => {
                                    return Err(Diagnostic::new(
                                        option.offset,
                                        "unknown or duplicate C representation option",
                                    ));
                                }
                            }
                        }
                        parser.expect(")")?;
                        if repr.packed && repr.alignment.is_some() {
                            return Err(Diagnostic::new(
                                parser.tokens[parser.index - 1].offset,
                                "packed and explicit alignment cannot be combined",
                            ));
                        }
                        repr
                    } else {
                        return Err(Diagnostic::new(
                            parser.tokens[parser.index].offset,
                            "expected 'C' or 'transparent' in repr(...)",
                        ));
                    };
                    representation = Some(parsed);
                } else {
                    if has_derive {
                        return Err(Diagnostic::new(
                            parser.tokens[parser.index].offset,
                            "duplicate derive modifier",
                        ));
                    }
                    has_derive = true;
                    parser.take();
                    parser.expect("(")?;
                    if parser.at(")") {
                        return Err(Diagnostic::new(
                            parser.tokens[parser.index].offset,
                            "derive(...) requires at least one interface",
                        ));
                    }
                    while !parser.at(")") {
                        let item = parser.name()?;
                        if !matches!(item.text.as_str(), "Eq" | "Ord") {
                            return Err(Diagnostic::new(
                                item.offset,
                                "unknown derive option; expected 'Eq' or 'Ord'",
                            ));
                        }
                        if derives.iter().any(|existing| existing.text == item.text) {
                            return Err(Diagnostic::new(item.offset, "duplicate derive option"));
                        }
                        derives.push(item);
                        if !parser.comma()? {
                            break;
                        }
                    }
                    parser.expect(")")?;
                }
            }
            let local = parser.at("local");
            if local {
                parser.take();
            }
            if let Some(repr) = representation
                && !(parser.at("struct") || (repr.transparent && parser.at("resource")))
            {
                return Err(Diagnostic::new(
                    parser.tokens[parser.index].offset,
                    if repr.transparent {
                        "repr(...) requires a struct"
                    } else {
                        "repr(C) requires a struct"
                    },
                ));
            }
            if parser.at("struct") || parser.at("resource") {
                let resource = parser.at("resource");
                if resource {
                    parser.take();
                    parser.expect("struct")?;
                } else {
                    parser.take();
                }
                let name = parser.name()?;
                let (lifetimes, generics) =
                    parser.generic_parameters_named("duplicate type parameter")?;
                let (fields, tuple) = if parser.at("(") {
                    (parser.tuple_fields()?, true)
                } else {
                    (parser.fields()?, false)
                };
                if representation.is_some_and(|r| r.transparent) && fields.len() != 1 {
                    return Err(Diagnostic::new(
                        name.offset,
                        "repr(transparent) requires a struct with exactly one field",
                    ));
                }
                if !derives.is_empty() && resource {
                    return Err(Diagnostic::new(
                        derives[0].offset,
                        "derive cannot be used on resource structs; write an explicit impl instead",
                    ));
                }
                parser.record_declaration(start, name.offset);
                records.push(Record {
                    local,
                    representation,
                    derives,
                    name,
                    lifetimes,
                    generics,
                    visibility,
                    fields,
                    tuple,
                    resource,
                });
                return Ok(());
            }
            if local {
                return Err(Diagnostic::new(
                    parser.tokens[parser.index].offset,
                    "local requires a struct declaration",
                ));
            }
            if parser.at("enum") {
                parser.take();
                let name = parser.name()?;
                let (lifetimes, generics) =
                    parser.generic_parameters_named("duplicate type parameter")?;
                parser.expect("{")?;
                let mut variants = Vec::new();
                while !parser.at("}") {
                    let name = parser.name()?;
                    let payload = if parser.at("(") {
                        parser.take();
                        let mut elements = Vec::new();
                        while !parser.at(")") {
                            elements.push(parser.type_expr()?);
                            if !parser.comma()? {
                                break;
                            }
                        }
                        parser.expect(")")?;
                        Payload::Tuple(elements)
                    } else if parser.at("{") {
                        Payload::Record(parser.fields()?)
                    } else {
                        Payload::Unit
                    };
                    variants.push((name, payload));
                    if !parser.comma()? {
                        break;
                    }
                }
                parser.expect("}")?;
                parser.record_declaration(start, name.offset);
                enumerations.push(Enumeration {
                    derives,
                    name,
                    lifetimes,
                    generics,
                    visibility,
                    variants,
                });
                return Ok(());
            }
            if !derives.is_empty() {
                return Err(Diagnostic::new(
                    derives[0].offset,
                    "derive(...) requires a struct or enum",
                ));
            }
            if parser.at("interface") {
                parser.take();
                let name = parser.name()?;
                parser.expect("{")?;
                let mut methods = Vec::new();
                let mut types = Vec::new();
                let mut constants = Vec::new();
                while !parser.at("}") {
                    let member_start = parser.index;
                    if parser.at("type") {
                        let member = parser.associated_type(true)?;
                        parser.record_declaration(member_start, member.name.offset);
                        types.push(member);
                    } else if parser.at("const") {
                        let member = parser.associated_constant(true)?;
                        parser.record_declaration(member_start, member.name.offset);
                        constants.push(member);
                    } else {
                        let method = parser.function(Visibility::Public, true, false)?;
                        if method.inline && method.signature_only {
                            return Err(Diagnostic::new(
                                method.name.offset,
                                "inline requires a function body",
                            ));
                        }
                        parser.record_declaration(member_start, method.name.offset);
                        methods.push(method);
                    }
                }
                parser.expect("}")?;
                parser.record_declaration(start, name.offset);
                interfaces.push(Interface {
                    name,
                    visibility,
                    methods,
                    types,
                    constants,
                });
            } else if parser.at("impl") {
                if visibility != Visibility::Module {
                    return Err(Diagnostic::new(
                        parser.tokens[parser.index].offset,
                        "visibility modifiers belong on inherent methods, not on impl blocks",
                    ));
                }
                parser.take();
                let (lifetimes, generics) = parser.generic_parameters()?;
                let mut receiver_start = parser.index;
                let first = parser.type_expr()?;
                let (interface, ty) = if parser.at("for") {
                    if !matches!(first.kind, TypeKind::Name) {
                        return Err(Diagnostic::new(
                            first.token.offset,
                            "interface implementation requires an interface name before 'for'",
                        ));
                    }
                    parser.take();
                    receiver_start = parser.index;
                    (Some(first.token), parser.type_expr()?)
                } else {
                    (None, first)
                };
                parser.record_declaration(receiver_start, ty.token.offset);
                parser.expect("{")?;
                let mut methods = Vec::new();
                let mut types = Vec::new();
                let mut constants = Vec::new();
                while !parser.at("}") {
                    let member_start = parser.index;
                    if parser.at("type") {
                        if interface.is_none() {
                            return Err(Diagnostic::new(
                                parser.tokens[parser.index].offset,
                                "associated types require an interface implementation",
                            ));
                        }
                        let member = parser.associated_type(false)?;
                        parser.record_declaration(member_start, member.name.offset);
                        types.push(member);
                    } else if parser.at("const") {
                        if interface.is_none() {
                            return Err(Diagnostic::new(
                                parser.tokens[parser.index].offset,
                                "associated constants require an interface implementation",
                            ));
                        }
                        let member = parser.associated_constant(false)?;
                        parser.record_declaration(member_start, member.name.offset);
                        constants.push(member);
                    } else {
                        let method_visibility = if parser.at("pub") {
                            parser.take();
                            Visibility::Public
                        } else if parser.at("private") {
                            parser.take();
                            Visibility::Private
                        } else {
                            Visibility::Module
                        };
                        if interface.is_some() && method_visibility != Visibility::Module {
                            return Err(Diagnostic::new(
                                parser.tokens[parser.index - 1].offset,
                                "interface implementation methods inherit interface visibility",
                            ));
                        }
                        if parser.at("async") {
                            return Err(Diagnostic::new(
                                parser.tokens[parser.index].offset,
                                if interface.is_some() {
                                    "async interface implementations require an explicit task-storage contract and are not supported yet"
                                } else {
                                    "async inherent methods require an explicit task-storage contract and are not supported yet"
                                },
                            ));
                        }
                        let method = parser.function(method_visibility, false, false)?;
                        reject_non_plain_contracts(&method)?;
                        parser.record_declaration(member_start, method.name.offset);
                        methods.push(method);
                    }
                }
                parser.expect("}")?;
                implementations.push(Implementation {
                    lifetimes,
                    generics,
                    interface,
                    ty,
                    methods,
                    types,
                    constants,
                });
            } else {
                let function = parser.function(visibility, false, false)?;
                parser.record_declaration(start, function.name.offset);
                functions.push(function);
            }
            Ok(())
        })();
        if let Err(error) = result {
            errors.push(error);
            if errors.len() == crate::diagnostics::LIMIT {
                break;
            }
            if parser.index == start {
                parser.take();
            }
            while !parser.at("")
                && !parser.at("fn")
                && !parser.at("inline")
                && !parser.at("test")
                && !parser.at("law")
                && !parser.at("pub")
                && !parser.at("private")
                && !parser.at("struct")
                && !parser.at("enum")
                && !parser.at("static")
                && !parser.at("const")
                && !parser.at("cpp")
            {
                parser.take();
            }
        }
    }
    (
        Unit {
            #[cfg(feature = "host")]
            grouped_callee_starts: parser.grouped_callee_starts,
            #[cfg(feature = "host")]
            declaration_ranges: parser.declaration_ranges,
            tests,
            laws,
            constants,
            statics,
            runtime_implementations: Vec::new(),
            imports,
            cpp_imports,
            c_imports,
            functions,
            records,
            enumerations,
            interfaces,
            implementations,
            methods: Vec::new(),
            schemas,
            generated_records,
        },
        errors,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_utf8_string_reports_diagnostics_without_panicking() {
        let invalid_text = Token {
            offset: 4,
            end: 10,
            text: "\"\\xFF\"".to_owned(),
        };
        let error =
            decode_utf8_string(&invalid_text, "C header").expect_err("invalid UTF-8 must fail");
        assert_eq!(error.offset, 4);
        assert!(
            error.message.contains("text literal is not valid UTF-8"),
            "unexpected diagnostic: {}",
            error.message
        );

        let invalid_bytes = Token {
            offset: 4,
            end: 11,
            text: "b\"\\xFF\"".to_owned(),
        };
        let error =
            decode_utf8_string(&invalid_bytes, "C header").expect_err("non-UTF-8 bytes must fail");
        assert_eq!(error.offset, 4);
        assert!(
            error.message.contains("C header must be valid UTF-8"),
            "unexpected diagnostic: {}",
            error.message
        );
    }
}

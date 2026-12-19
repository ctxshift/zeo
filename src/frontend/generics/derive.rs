use super::{
    BTreeMap, E, Environment, Expansion, Expression, Failure, Function, Implementation, Result, S,
    Token, Type, TypeExpr, TypeKind, Types, Visibility, interfaces,
};
use crate::aggregate::Shape;
use crate::memory::Kind as MemoryKind;
use crate::syntax::{
    Arm, GenericArgument, GenericParameter, Implementation as SyntaxImplementation,
    PatternBindings, Payload,
};

fn sym_token(anchor: &Token, text: impl Into<String>) -> Token {
    Token {
        text: text.into(),
        offset: anchor.offset,
        end: anchor.end,
    }
}

fn name_expr(anchor: &Token, text: impl Into<String>) -> Expression {
    Expression {
        token: sym_token(anchor, text),
        kind: E::Name,
    }
}

fn lit_expr(anchor: &Token, text: impl Into<String>) -> Expression {
    Expression {
        token: sym_token(anchor, text),
        kind: E::Literal,
    }
}

fn ref_self_type(anchor: &Token) -> TypeExpr {
    TypeExpr {
        token: sym_token(anchor, "&"),
        kind: TypeKind::Reference {
            inner: Box::new(TypeExpr {
                token: sym_token(anchor, "Self"),
                kind: TypeKind::Name,
            }),
            mutable: false,
            lifetime: None,
        },
    }
}

fn resolved_ref_type(types: &mut Types, ty: Type, anchor: &Token) -> Result<TypeExpr> {
    let reference = types.reference(ty, false, anchor)?;
    Ok(TypeExpr {
        token: sym_token(anchor, "&"),
        kind: TypeKind::Resolved(reference),
    })
}

fn borrow_field_expr(anchor: &Token, var: &str, field_name: &Token) -> Expression {
    Expression {
        token: sym_token(anchor, "&"),
        kind: E::Borrow {
            mutable: false,
            inner: Box::new(Expression {
                token: sym_token(anchor, &field_name.text),
                kind: E::Field(
                    Box::new(name_expr(anchor, var)),
                    sym_token(anchor, &field_name.text),
                ),
            }),
        },
    }
}

fn borrow_local_expr(anchor: &Token, var: &str) -> Expression {
    Expression {
        token: sym_token(anchor, "&"),
        kind: E::Borrow {
            mutable: false,
            inner: Box::new(name_expr(anchor, var)),
        },
    }
}

fn borrow_index_expr(anchor: &Token, var: &str, index_var: &str) -> Expression {
    Expression {
        token: sym_token(anchor, "&"),
        kind: E::Borrow {
            mutable: false,
            inner: Box::new(Expression {
                token: sym_token(anchor, "]"),
                kind: E::Index(
                    Box::new(name_expr(anchor, var)),
                    Box::new(name_expr(anchor, index_var)),
                ),
            }),
        },
    }
}

fn deref_var_expr(anchor: &Token, var: &str) -> Expression {
    Expression {
        token: sym_token(anchor, "*"),
        kind: E::Deref(Box::new(name_expr(anchor, var))),
    }
}

fn qualified_op_call(
    anchor: &Token,
    iface: &str,
    method: &str,
    ty: &TypeExpr,
    left: Expression,
    right: Expression,
) -> Expression {
    Expression {
        token: anchor.clone(),
        kind: E::Call(
            Box::new(Expression {
                token: anchor.clone(),
                kind: E::Specialize(
                    Box::new(name_expr(anchor, format!("{iface}.{method}"))),
                    vec![GenericArgument::Type(ty.clone())],
                ),
            }),
            vec![left, right],
        ),
    }
}

fn direct_call_expr(
    anchor: &Token,
    target: String,
    left: Expression,
    right: Expression,
) -> Expression {
    Expression {
        token: anchor.clone(),
        kind: E::Call(Box::new(name_expr(anchor, target)), vec![left, right]),
    }
}

fn order_match_stmt(anchor: &Token, cmp_call: Expression) -> S {
    S::Match {
        dispatch: false,
        value: cmp_call,
        arms: vec![
            Arm {
                name: sym_token(anchor, "Order.Less"),
                integer: None,
                bindings: PatternBindings::Unit,
                guard: None,
                body: vec![S::Return(
                    anchor.clone(),
                    Some(name_expr(anchor, "Order.Less")),
                )],
                tail: None,
            },
            Arm {
                name: sym_token(anchor, "Order.Greater"),
                integer: None,
                bindings: PatternBindings::Unit,
                guard: None,
                body: vec![S::Return(
                    anchor.clone(),
                    Some(name_expr(anchor, "Order.Greater")),
                )],
                tail: None,
            },
            Arm {
                name: sym_token(anchor, "Order.Equal"),
                integer: None,
                bindings: PatternBindings::Unit,
                guard: None,
                body: Vec::new(),
                tail: None,
            },
        ],
    }
}

fn if_not_eq_return_false(anchor: &Token, eq_call: Expression) -> S {
    S::If {
        comptime: false,
        condition: Expression {
            token: sym_token(anchor, "!"),
            kind: E::Not(Box::new(eq_call)),
        },
        yes: vec![S::Return(anchor.clone(), Some(lit_expr(anchor, "false")))],
        no: Vec::new(),
    }
}

fn target_type_expr(
    anchor: &Token,
    name: &Token,
    lifetimes: &[Token],
    generics: &[GenericParameter],
) -> TypeExpr {
    if lifetimes.is_empty() && generics.is_empty() {
        return TypeExpr {
            token: sym_token(anchor, &name.text),
            kind: TypeKind::Name,
        };
    }
    let mut args: Vec<TypeExpr> = lifetimes
        .iter()
        .map(|lt| TypeExpr {
            token: sym_token(anchor, &lt.text),
            kind: TypeKind::Name,
        })
        .collect();
    for param in generics {
        let param_tok = match param {
            GenericParameter::Type(tok, _) | GenericParameter::Value(tok, _) => tok,
        };
        args.push(TypeExpr {
            token: sym_token(anchor, &param_tok.text),
            kind: TypeKind::Name,
        });
    }
    TypeExpr {
        token: sym_token(anchor, &name.text),
        kind: TypeKind::Applied(args),
    }
}

fn unit_variant_bindings(anchor: &Token, payload: &Payload) -> PatternBindings {
    match payload {
        Payload::Unit => PatternBindings::Unit,
        Payload::Tuple(elements) => {
            PatternBindings::Tuple(vec![sym_token(anchor, "_"); elements.len()])
        }
        Payload::Record(fields) => PatternBindings::Record(
            fields
                .iter()
                .map(|(f, _, _)| (f.clone(), sym_token(anchor, "_")))
                .collect(),
        ),
    }
}

fn payload_variant_bindings(
    anchor: &Token,
    payload: &Payload,
    prefix: &str,
) -> (PatternBindings, Vec<(String, TypeExpr)>) {
    match payload {
        Payload::Unit => (PatternBindings::Unit, Vec::new()),
        Payload::Tuple(elements) => {
            let mut names = Vec::with_capacity(elements.len());
            let mut items = Vec::with_capacity(elements.len());
            for (i, ty) in elements.iter().enumerate() {
                let var = format!("{prefix}{i}");
                names.push(sym_token(anchor, &var));
                items.push((var, ty.clone()));
            }
            (PatternBindings::Tuple(names), items)
        }
        Payload::Record(fields) => {
            let mut pairs = Vec::with_capacity(fields.len());
            let mut items = Vec::with_capacity(fields.len());
            for (i, (fname, fty, _)) in fields.iter().enumerate() {
                let var = format!("{prefix}{i}");
                pairs.push((sym_token(anchor, &fname.text), sym_token(anchor, &var)));
                items.push((var, fty.clone()));
            }
            (PatternBindings::Record(pairs), items)
        }
    }
}

fn enum_tag_local_stmt(
    anchor: &Token,
    var_name: &str,
    subject_var: &str,
    enum_name: &str,
    variants: &[(Token, Payload)],
) -> S {
    let arms = variants
        .iter()
        .enumerate()
        .map(|(tag, (vname, payload))| Arm {
            name: sym_token(anchor, format!("{enum_name}.{}", vname.text)),
            integer: None,
            bindings: unit_variant_bindings(anchor, payload),
            guard: None,
            body: Vec::new(),
            tail: Some(Box::new(lit_expr(anchor, tag.to_string()))),
        })
        .collect();
    S::Local {
        name: sym_token(anchor, var_name),
        mutable: false,
        ty: Some(TypeExpr {
            token: sym_token(anchor, "u32"),
            kind: TypeKind::Name,
        }),
        value: Some(Expression {
            token: anchor.clone(),
            kind: E::Match {
                value: Box::new(deref_var_expr(anchor, subject_var)),
                arms,
            },
        }),
    }
}

fn build_record_eq_body(
    anchor: &Token,
    fields: &[(Token, TypeExpr, Visibility)],
    packed: bool,
) -> Vec<S> {
    let mut body = Vec::new();
    for (i, (fname, fty, _)) in fields.iter().enumerate() {
        let (left_arg, right_arg) = if packed {
            let lv = format!("zeo_l{i}");
            let rv = format!("zeo_r{i}");
            body.push(S::Local {
                name: sym_token(anchor, &lv),
                mutable: false,
                ty: None,
                value: Some(Expression {
                    token: sym_token(anchor, &fname.text),
                    kind: E::Field(
                        Box::new(name_expr(anchor, "left")),
                        sym_token(anchor, &fname.text),
                    ),
                }),
            });
            body.push(S::Local {
                name: sym_token(anchor, &rv),
                mutable: false,
                ty: None,
                value: Some(Expression {
                    token: sym_token(anchor, &fname.text),
                    kind: E::Field(
                        Box::new(name_expr(anchor, "right")),
                        sym_token(anchor, &fname.text),
                    ),
                }),
            });
            (
                borrow_local_expr(anchor, &lv),
                borrow_local_expr(anchor, &rv),
            )
        } else {
            (
                borrow_field_expr(anchor, "left", fname),
                borrow_field_expr(anchor, "right", fname),
            )
        };
        let call = qualified_op_call(anchor, "$builtin_Eq", "eq", fty, left_arg, right_arg);
        body.push(if_not_eq_return_false(anchor, call));
    }
    body.push(S::Return(anchor.clone(), Some(lit_expr(anchor, "true"))));
    body
}

fn build_record_ord_body(
    anchor: &Token,
    fields: &[(Token, TypeExpr, Visibility)],
    packed: bool,
) -> Vec<S> {
    if fields.is_empty() {
        return vec![S::Return(
            anchor.clone(),
            Some(name_expr(anchor, "Order.Equal")),
        )];
    }
    let mut body = Vec::new();
    for (i, (fname, fty, _)) in fields.iter().enumerate() {
        let (left_arg, right_arg) = if packed {
            let lv = format!("zeo_l{i}");
            let rv = format!("zeo_r{i}");
            body.push(S::Local {
                name: sym_token(anchor, &lv),
                mutable: false,
                ty: None,
                value: Some(Expression {
                    token: sym_token(anchor, &fname.text),
                    kind: E::Field(
                        Box::new(name_expr(anchor, "left")),
                        sym_token(anchor, &fname.text),
                    ),
                }),
            });
            body.push(S::Local {
                name: sym_token(anchor, &rv),
                mutable: false,
                ty: None,
                value: Some(Expression {
                    token: sym_token(anchor, &fname.text),
                    kind: E::Field(
                        Box::new(name_expr(anchor, "right")),
                        sym_token(anchor, &fname.text),
                    ),
                }),
            });
            (
                borrow_local_expr(anchor, &lv),
                borrow_local_expr(anchor, &rv),
            )
        } else {
            (
                borrow_field_expr(anchor, "left", fname),
                borrow_field_expr(anchor, "right", fname),
            )
        };
        let call = qualified_op_call(anchor, "$builtin_Ord", "cmp", fty, left_arg, right_arg);
        if i + 1 == fields.len() {
            body.push(S::Return(anchor.clone(), Some(call)));
        } else {
            body.push(order_match_stmt(anchor, call));
        }
    }
    body
}

fn build_enum_eq_body(anchor: &Token, enum_name: &str, variants: &[(Token, Payload)]) -> Vec<S> {
    let has_payload = variants.iter().any(|(_, p)| !matches!(p, Payload::Unit));
    if !has_payload {
        if variants.len() <= 1 {
            return vec![S::Return(anchor.clone(), Some(lit_expr(anchor, "true")))];
        }
        return vec![
            enum_tag_local_stmt(anchor, "zeo_lt", "left", enum_name, variants),
            enum_tag_local_stmt(anchor, "zeo_rt", "right", enum_name, variants),
            S::Return(
                anchor.clone(),
                Some(Expression {
                    token: sym_token(anchor, "=="),
                    kind: E::Binary(
                        Box::new(name_expr(anchor, "zeo_lt")),
                        Box::new(name_expr(anchor, "zeo_rt")),
                    ),
                }),
            ),
        ];
    }

    let arms = variants
        .iter()
        .map(|(vname, payload)| {
            let full_variant = format!("{enum_name}.{}", vname.text);
            let (outer_bindings, left_vars) = payload_variant_bindings(anchor, payload, "zeo_l");
            let (inner_bindings, right_vars) = payload_variant_bindings(anchor, payload, "zeo_r");
            let mut match_body = Vec::new();
            for ((lvar, fty), (rvar, _)) in left_vars.iter().zip(right_vars.iter()) {
                let call = qualified_op_call(
                    anchor,
                    "$builtin_Eq",
                    "eq",
                    fty,
                    borrow_local_expr(anchor, lvar),
                    borrow_local_expr(anchor, rvar),
                );
                match_body.push(if_not_eq_return_false(anchor, call));
            }
            match_body.push(S::Return(anchor.clone(), Some(lit_expr(anchor, "true"))));
            let mut inner_arms = vec![Arm {
                name: sym_token(anchor, &full_variant),
                integer: None,
                bindings: inner_bindings,
                guard: None,
                body: match_body,
                tail: None,
            }];
            if variants.len() > 1 {
                inner_arms.push(Arm {
                    name: sym_token(anchor, "_"),
                    integer: None,
                    bindings: PatternBindings::Unit,
                    guard: None,
                    body: vec![S::Return(anchor.clone(), Some(lit_expr(anchor, "false")))],
                    tail: None,
                });
            }
            Arm {
                name: sym_token(anchor, full_variant),
                integer: None,
                bindings: outer_bindings,
                guard: None,
                body: vec![S::Match {
                    dispatch: false,
                    value: deref_var_expr(anchor, "right"),
                    arms: inner_arms,
                }],
                tail: None,
            }
        })
        .collect();

    vec![S::Match {
        dispatch: false,
        value: deref_var_expr(anchor, "left"),
        arms,
    }]
}

fn build_enum_ord_body(anchor: &Token, enum_name: &str, variants: &[(Token, Payload)]) -> Vec<S> {
    let has_payload = variants.iter().any(|(_, p)| !matches!(p, Payload::Unit));
    if variants.len() <= 1 && !has_payload {
        return vec![S::Return(
            anchor.clone(),
            Some(name_expr(anchor, "Order.Equal")),
        )];
    }

    let mut body = Vec::new();
    if variants.len() > 1 {
        body.push(enum_tag_local_stmt(
            anchor, "zeo_lt", "left", enum_name, variants,
        ));
        body.push(enum_tag_local_stmt(
            anchor, "zeo_rt", "right", enum_name, variants,
        ));
        body.push(S::If {
            comptime: false,
            condition: Expression {
                token: sym_token(anchor, "<"),
                kind: E::Binary(
                    Box::new(name_expr(anchor, "zeo_lt")),
                    Box::new(name_expr(anchor, "zeo_rt")),
                ),
            },
            yes: vec![S::Return(
                anchor.clone(),
                Some(name_expr(anchor, "Order.Less")),
            )],
            no: Vec::new(),
        });
        body.push(S::If {
            comptime: false,
            condition: Expression {
                token: sym_token(anchor, ">"),
                kind: E::Binary(
                    Box::new(name_expr(anchor, "zeo_lt")),
                    Box::new(name_expr(anchor, "zeo_rt")),
                ),
            },
            yes: vec![S::Return(
                anchor.clone(),
                Some(name_expr(anchor, "Order.Greater")),
            )],
            no: Vec::new(),
        });
    }

    if !has_payload {
        body.push(S::Return(
            anchor.clone(),
            Some(name_expr(anchor, "Order.Equal")),
        ));
        return body;
    }

    let arms = variants
        .iter()
        .map(|(vname, payload)| {
            let full_variant = format!("{enum_name}.{}", vname.text);
            if matches!(payload, Payload::Unit) {
                return Arm {
                    name: sym_token(anchor, full_variant),
                    integer: None,
                    bindings: PatternBindings::Unit,
                    guard: None,
                    body: vec![S::Return(
                        anchor.clone(),
                        Some(name_expr(anchor, "Order.Equal")),
                    )],
                    tail: None,
                };
            }
            let (outer_bindings, left_vars) = payload_variant_bindings(anchor, payload, "zeo_l");
            let (inner_bindings, right_vars) = payload_variant_bindings(anchor, payload, "zeo_r");
            let mut match_body = Vec::new();
            let count = left_vars.len();
            if count == 0 {
                match_body.push(S::Return(
                    anchor.clone(),
                    Some(name_expr(anchor, "Order.Equal")),
                ));
            }
            for (idx, ((lvar, fty), (rvar, _))) in
                left_vars.iter().zip(right_vars.iter()).enumerate()
            {
                let call = qualified_op_call(
                    anchor,
                    "$builtin_Ord",
                    "cmp",
                    fty,
                    borrow_local_expr(anchor, lvar),
                    borrow_local_expr(anchor, rvar),
                );
                if idx + 1 == count {
                    match_body.push(S::Return(anchor.clone(), Some(call)));
                } else {
                    match_body.push(order_match_stmt(anchor, call));
                }
            }
            let mut inner_arms = vec![Arm {
                name: sym_token(anchor, &full_variant),
                integer: None,
                bindings: inner_bindings,
                guard: None,
                body: match_body,
                tail: None,
            }];
            if variants.len() > 1 {
                inner_arms.push(Arm {
                    name: sym_token(anchor, "_"),
                    integer: None,
                    bindings: PatternBindings::Unit,
                    guard: None,
                    body: vec![S::Return(
                        anchor.clone(),
                        Some(name_expr(anchor, "Order.Equal")),
                    )],
                    tail: None,
                });
            }
            Arm {
                name: sym_token(anchor, full_variant),
                integer: None,
                bindings: outer_bindings,
                guard: None,
                body: vec![S::Match {
                    dispatch: false,
                    value: deref_var_expr(anchor, "right"),
                    arms: inner_arms,
                }],
                tail: None,
            }
        })
        .collect();

    body.push(S::Match {
        dispatch: false,
        value: deref_var_expr(anchor, "left"),
        arms,
    });
    body
}

impl Expansion {
    fn derived_generics(
        &self,
        file: usize,
        generics: &[GenericParameter],
        anchor: &Token,
        bound_iface: usize,
        need_copy: bool,
    ) -> Vec<GenericParameter> {
        let bound_name = if bound_iface == self.builtin_eq {
            "$builtin_Eq"
        } else {
            "$builtin_Ord"
        };
        generics
            .iter()
            .map(|param| match param {
                GenericParameter::Type(name, bounds) => {
                    let mut updated = bounds.clone();
                    let already_has_iface = updated.iter().any(|existing| {
                        existing.text == bound_name
                            || self.interface(file, existing).ok() == Some(bound_iface)
                    });
                    if !already_has_iface {
                        updated.push(sym_token(anchor, bound_name));
                    }
                    if need_copy && !updated.iter().any(|b| b.text == "Copy") {
                        updated.push(sym_token(anchor, "Copy"));
                    }
                    GenericParameter::Type(name.clone(), updated)
                }
                GenericParameter::Value(name, ty) => {
                    GenericParameter::Value(name.clone(), ty.clone())
                }
            })
            .collect()
    }

    pub(super) fn register_derived_implementations(&mut self) -> std::result::Result<(), Failure> {
        let records: Vec<_> = self
            .project
            .sources
            .iter()
            .enumerate()
            .flat_map(|(file, source)| {
                source
                    .unit
                    .records
                    .iter()
                    .filter(|r| !r.derives.is_empty())
                    .map(move |r| (file, r.clone()))
            })
            .collect();
        let enumerations: Vec<_> = self
            .project
            .sources
            .iter()
            .enumerate()
            .flat_map(|(file, source)| {
                source
                    .unit
                    .enumerations
                    .iter()
                    .filter(|e| !e.derives.is_empty())
                    .map(move |e| (file, e.clone()))
            })
            .collect();

        for (file, record) in records {
            let packed = record.representation.is_some_and(|r| r.packed);
            let target_ty = target_type_expr(
                &record.name,
                &record.name,
                &record.lifetimes,
                &record.generics,
            );
            for derive_tok in &record.derives {
                let is_eq = derive_tok.text == "Eq";
                let (bound_iface, iface_tok, method_name, result_name, body) = if is_eq {
                    (
                        self.builtin_eq,
                        sym_token(derive_tok, "$builtin_Eq"),
                        "eq",
                        "bool",
                        build_record_eq_body(derive_tok, &record.fields, packed),
                    )
                } else {
                    (
                        self.builtin_ord,
                        sym_token(derive_tok, "$builtin_Ord"),
                        "cmp",
                        "Order",
                        build_record_ord_body(derive_tok, &record.fields, packed),
                    )
                };
                let impl_generics =
                    self.derived_generics(file, &record.generics, derive_tok, bound_iface, false);
                let decl = SyntaxImplementation {
                    lifetimes: record.lifetimes.clone(),
                    generics: impl_generics,
                    interface: Some(iface_tok),
                    ty: target_ty.clone(),
                    methods: vec![Function {
                        asynchronous: false,
                        portable: false,
                        inline: false,
                        boundary: None,
                        link_name: None,
                        unsafe_call: false,
                        name: sym_token(derive_tok, method_name),
                        visibility: Visibility::Public,
                        parameters: vec![
                            (sym_token(derive_tok, "left"), ref_self_type(derive_tok)),
                            (sym_token(derive_tok, "right"), ref_self_type(derive_tok)),
                        ],
                        result: TypeExpr {
                            token: sym_token(derive_tok, result_name),
                            kind: TypeKind::Name,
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
                    }],
                    types: Vec::new(),
                    constants: Vec::new(),
                };
                if !decl.generics.is_empty() || !decl.lifetimes.is_empty() {
                    self.generic_implementations.push((file, decl));
                } else {
                    self.implementation(file, &decl)
                        .map_err(|e| self.project.sources[file].diagnostic(e))?;
                }
            }
        }

        for (file, enumeration) in enumerations {
            let has_payload = enumeration
                .variants
                .iter()
                .any(|(_, p)| !matches!(p, Payload::Unit));
            let target_ty = target_type_expr(
                &enumeration.name,
                &enumeration.name,
                &enumeration.lifetimes,
                &enumeration.generics,
            );
            for derive_tok in &enumeration.derives {
                let is_eq = derive_tok.text == "Eq";
                let (bound_iface, iface_tok, method_name, result_name, body) = if is_eq {
                    (
                        self.builtin_eq,
                        sym_token(derive_tok, "$builtin_Eq"),
                        "eq",
                        "bool",
                        build_enum_eq_body(
                            derive_tok,
                            &enumeration.name.text,
                            &enumeration.variants,
                        ),
                    )
                } else {
                    (
                        self.builtin_ord,
                        sym_token(derive_tok, "$builtin_Ord"),
                        "cmp",
                        "Order",
                        build_enum_ord_body(
                            derive_tok,
                            &enumeration.name.text,
                            &enumeration.variants,
                        ),
                    )
                };
                let impl_generics = self.derived_generics(
                    file,
                    &enumeration.generics,
                    derive_tok,
                    bound_iface,
                    has_payload,
                );
                let decl = SyntaxImplementation {
                    lifetimes: enumeration.lifetimes.clone(),
                    generics: impl_generics,
                    interface: Some(iface_tok),
                    ty: target_ty.clone(),
                    methods: vec![Function {
                        asynchronous: false,
                        portable: false,
                        inline: false,
                        boundary: None,
                        link_name: None,
                        unsafe_call: false,
                        name: sym_token(derive_tok, method_name),
                        visibility: Visibility::Public,
                        parameters: vec![
                            (sym_token(derive_tok, "left"), ref_self_type(derive_tok)),
                            (sym_token(derive_tok, "right"), ref_self_type(derive_tok)),
                        ],
                        result: TypeExpr {
                            token: sym_token(derive_tok, result_name),
                            kind: TypeKind::Name,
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
                    }],
                    types: Vec::new(),
                    constants: Vec::new(),
                };
                if !decl.generics.is_empty() || !decl.lifetimes.is_empty() {
                    self.generic_implementations.push((file, decl));
                } else {
                    self.implementation(file, &decl)
                        .map_err(|e| self.project.sources[file].diagnostic(e))?;
                }
            }
        }
        Ok(())
    }

    fn resolve_builtin_element_target(
        &mut self,
        interface: usize,
        ty: Type,
        offset: usize,
        parent_env: Option<&Environment>,
    ) -> Result<Option<(usize, String)>> {
        let method_name = if interface == self.builtin_eq {
            "eq"
        } else {
            "cmp"
        };
        if self.abstract_mode
            && let Some(env) = parent_env
            && env.bounds.contains(&(ty, interface))
        {
            return Ok(env
                .candidates
                .iter()
                .find(|m| {
                    m.receiver == ty && m.interface == Some(interface) && m.name == method_name
                })
                .map(|m| m.target.clone()));
        }
        self.ensure_implementation(ty, interface, offset, parent_env, None)?;
        Ok(self
            .implementations
            .iter()
            .find(|i| i.interface == Some(interface) && i.ty == ty)
            .and_then(|i| i.methods.get(method_name).cloned()))
    }

    pub(in crate::frontend::generics) fn synthesize_builtin_impl(
        &mut self,
        interface: usize,
        ty: Type,
        offset: usize,
        parent_env: Option<&Environment>,
    ) -> Result<()> {
        if interface != self.builtin_eq && interface != self.builtin_ord {
            return Ok(());
        }
        if self
            .implementations
            .iter()
            .any(|i| i.interface == Some(interface) && i.ty == ty)
        {
            return Ok(());
        }
        let anchor = Token {
            text: String::new(),
            offset: 0,
            end: 0,
        };
        let is_eq = interface == self.builtin_eq;
        let method_name = if is_eq { "eq" } else { "cmp" };

        let body: Vec<S> = if matches!(ty, Type::Bool | Type::Integer(_))
            || matches!(
                self.types.memory_kind(ty),
                Some(MemoryKind::Text | MemoryKind::String)
            )
            || (is_eq
                && (matches!(ty, Type::Float(_)) || self.types.is_builtin_unit_enum(ty).is_some()))
            || (!is_eq
                && self.types.is_builtin_unit_enum(ty)
                    == Some(crate::aggregate::EnumerationKind::Order))
        {
            if is_eq {
                vec![S::Return(
                    anchor.clone(),
                    Some(Expression {
                        token: sym_token(&anchor, "=="),
                        kind: E::Binary(
                            Box::new(deref_var_expr(&anchor, "left")),
                            Box::new(deref_var_expr(&anchor, "right")),
                        ),
                    }),
                )]
            } else {
                vec![
                    S::If {
                        comptime: false,
                        condition: Expression {
                            token: sym_token(&anchor, "<"),
                            kind: E::Binary(
                                Box::new(deref_var_expr(&anchor, "left")),
                                Box::new(deref_var_expr(&anchor, "right")),
                            ),
                        },
                        yes: vec![S::Return(
                            anchor.clone(),
                            Some(name_expr(&anchor, "Order.Less")),
                        )],
                        no: Vec::new(),
                    },
                    S::If {
                        comptime: false,
                        condition: Expression {
                            token: sym_token(&anchor, ">"),
                            kind: E::Binary(
                                Box::new(deref_var_expr(&anchor, "left")),
                                Box::new(deref_var_expr(&anchor, "right")),
                            ),
                        },
                        yes: vec![S::Return(
                            anchor.clone(),
                            Some(name_expr(&anchor, "Order.Greater")),
                        )],
                        no: Vec::new(),
                    },
                    S::Return(anchor.clone(), Some(name_expr(&anchor, "Order.Equal"))),
                ]
            }
        } else if let Type::Aggregate(key) = ty {
            match self.types.get(key).clone() {
                Shape::Tuple(elements) => {
                    let mut targets = Vec::with_capacity(elements.len());
                    for el in elements {
                        let Some(target) =
                            self.resolve_builtin_element_target(interface, el, offset, parent_env)?
                        else {
                            return Ok(());
                        };
                        targets.push(target);
                    }
                    let mut stmts = Vec::new();
                    let count = targets.len();
                    for (i, (owner, target_name)) in targets.into_iter().enumerate() {
                        let qualified = self.qualify(0, owner, &target_name, &anchor);
                        let ftok = sym_token(&anchor, i.to_string());
                        let call = direct_call_expr(
                            &anchor,
                            qualified,
                            borrow_field_expr(&anchor, "left", &ftok),
                            borrow_field_expr(&anchor, "right", &ftok),
                        );
                        if is_eq {
                            stmts.push(if_not_eq_return_false(&anchor, call));
                        } else if i + 1 == count {
                            stmts.push(S::Return(anchor.clone(), Some(call)));
                        } else {
                            stmts.push(order_match_stmt(&anchor, call));
                        }
                    }
                    if is_eq {
                        stmts.push(S::Return(anchor.clone(), Some(lit_expr(&anchor, "true"))));
                    } else if count == 0 {
                        stmts.push(S::Return(
                            anchor.clone(),
                            Some(name_expr(&anchor, "Order.Equal")),
                        ));
                    }
                    stmts
                }
                Shape::Array { element, length } => {
                    let Some((owner, target_name)) = self
                        .resolve_builtin_element_target(interface, element, offset, parent_env)?
                    else {
                        return Ok(());
                    };
                    if length == 0 {
                        vec![S::Return(
                            anchor.clone(),
                            Some(if is_eq {
                                lit_expr(&anchor, "true")
                            } else {
                                name_expr(&anchor, "Order.Equal")
                            }),
                        )]
                    } else {
                        let qualified = self.qualify(0, owner, &target_name, &anchor);
                        let call = direct_call_expr(
                            &anchor,
                            qualified,
                            borrow_index_expr(&anchor, "left", "zeo_i"),
                            borrow_index_expr(&anchor, "right", "zeo_i"),
                        );
                        let loop_step = if is_eq {
                            if_not_eq_return_false(&anchor, call)
                        } else {
                            order_match_stmt(&anchor, call)
                        };
                        vec![
                            S::For {
                                label: None,
                                var: sym_token(&anchor, "zeo_i"),
                                start: lit_expr(&anchor, "0"),
                                end: lit_expr(&anchor, length.to_string()),
                                inclusive: false,
                                body: vec![loop_step],
                            },
                            S::Return(
                                anchor.clone(),
                                Some(if is_eq {
                                    lit_expr(&anchor, "true")
                                } else {
                                    name_expr(&anchor, "Order.Equal")
                                }),
                            ),
                        ]
                    }
                }
                Shape::Enumeration {
                    kind: crate::aggregate::EnumerationKind::Option,
                    ..
                } if is_eq => {
                    let inner = self.types.option_parts(ty).expect("Option element type");
                    if self.types.owns_resources(inner) {
                        return Ok(());
                    }
                    let Some((owner, target_name)) =
                        self.resolve_builtin_element_target(interface, inner, offset, parent_env)?
                    else {
                        return Ok(());
                    };
                    let qualified = self.qualify(0, owner, &target_name, &anchor);
                    let call = direct_call_expr(
                        &anchor,
                        qualified,
                        borrow_local_expr(&anchor, "zeo_l"),
                        borrow_local_expr(&anchor, "zeo_r"),
                    );
                    vec![S::Match {
                        dispatch: false,
                        value: deref_var_expr(&anchor, "left"),
                        arms: vec![
                            Arm {
                                name: sym_token(&anchor, "Option.None"),
                                integer: None,
                                bindings: PatternBindings::Unit,
                                guard: None,
                                body: vec![S::Match {
                                    dispatch: false,
                                    value: deref_var_expr(&anchor, "right"),
                                    arms: vec![
                                        Arm {
                                            name: sym_token(&anchor, "Option.None"),
                                            integer: None,
                                            bindings: PatternBindings::Unit,
                                            guard: None,
                                            body: vec![S::Return(
                                                anchor.clone(),
                                                Some(lit_expr(&anchor, "true")),
                                            )],
                                            tail: None,
                                        },
                                        Arm {
                                            name: sym_token(&anchor, "Option.Some"),
                                            integer: None,
                                            bindings: PatternBindings::Tuple(vec![sym_token(
                                                &anchor, "_",
                                            )]),
                                            guard: None,
                                            body: vec![S::Return(
                                                anchor.clone(),
                                                Some(lit_expr(&anchor, "false")),
                                            )],
                                            tail: None,
                                        },
                                    ],
                                }],
                                tail: None,
                            },
                            Arm {
                                name: sym_token(&anchor, "Option.Some"),
                                integer: None,
                                bindings: PatternBindings::Tuple(vec![sym_token(&anchor, "zeo_l")]),
                                guard: None,
                                body: vec![S::Match {
                                    dispatch: false,
                                    value: deref_var_expr(&anchor, "right"),
                                    arms: vec![
                                        Arm {
                                            name: sym_token(&anchor, "Option.None"),
                                            integer: None,
                                            bindings: PatternBindings::Unit,
                                            guard: None,
                                            body: vec![S::Return(
                                                anchor.clone(),
                                                Some(lit_expr(&anchor, "false")),
                                            )],
                                            tail: None,
                                        },
                                        Arm {
                                            name: sym_token(&anchor, "Option.Some"),
                                            integer: None,
                                            bindings: PatternBindings::Tuple(vec![sym_token(
                                                &anchor, "zeo_r",
                                            )]),
                                            guard: None,
                                            body: vec![S::Return(anchor.clone(), Some(call))],
                                            tail: None,
                                        },
                                    ],
                                }],
                                tail: None,
                            },
                        ],
                    }]
                }
                _ => return Ok(()),
            }
        } else {
            return Ok(());
        };

        let result_ty = if is_eq {
            Type::Bool
        } else {
            self.types.order()
        };
        let fn_name = self.implementation_name(interface, ty, method_name);
        let param_ty = resolved_ref_type(&mut self.types, ty, &anchor)?;
        let func = Function {
            asynchronous: false,
            portable: false,
            inline: false,
            boundary: None,
            link_name: None,
            unsafe_call: false,
            name: sym_token(&anchor, &fn_name),
            visibility: Visibility::Public,
            parameters: vec![
                (sym_token(&anchor, "left"), param_ty.clone()),
                (sym_token(&anchor, "right"), param_ty),
            ],
            result: TypeExpr {
                token: sym_token(&anchor, if is_eq { "bool" } else { "Order" }),
                kind: TypeKind::Resolved(result_ty),
            },
            body,
            lifetimes: Vec::new(),
            outlives: Vec::new(),
            generics: Vec::new(),
            signature_only: false,
            contracts: Vec::new(),
            associated_constant: false,
            methods: if self.abstract_mode {
                parent_env.map_or_else(Vec::new, |e| e.candidates.clone())
            } else {
                Vec::new()
            },
            generator: None,
        };
        self.project.sources[0].unit.functions.push(func);

        let iface_method = self.interfaces[interface].declaration.methods[0].clone();
        let iface_name = self.interfaces[interface].declaration.name.text.clone();
        let mut methods = BTreeMap::new();
        methods.insert(method_name.into(), (0, fn_name.clone()));
        let mut candidates = Vec::new();
        if let Some(candidate) = interfaces::receiver_method(
            &iface_method,
            ty,
            0,
            &fn_name,
            &iface_name,
            interface,
            true,
        ) {
            candidates.push(candidate);
        }
        self.implementations.push(Implementation {
            file: 0,
            interface: Some(interface),
            ty,
            methods,
            types: BTreeMap::new(),
            type_origins: BTreeMap::new(),
            constants: BTreeMap::new(),
            method_visibilities: BTreeMap::new(),
            candidates,
        });
        if !self.instantiated_impls.contains(&(interface, ty)) {
            self.instantiated_impls.push((interface, ty));
        }
        Ok(())
    }
}

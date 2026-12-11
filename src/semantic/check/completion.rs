use super::{Checker, E, Token, Type, syntax};
use crate::symbols::{Completion, MatchCompletion, PatternCompletion, SymbolKind};

fn receiver_prefix<'a>(token: &'a Token, source: &str, cursor: usize) -> Option<&'a str> {
    let before_cursor = source.get(token.offset..cursor)?;
    let dots = syntax::lex(before_cursor)
        .ok()?
        .iter()
        .filter(|part| part.text == ".")
        .count();
    let (end, _) = token.text.match_indices('.').nth(dots.checked_sub(1)?)?;
    Some(&token.text[..end])
}

impl Checker<'_> {
    pub(super) fn capture_match_completion(
        &mut self,
        subject: &syntax::Expression,
        arms: &[syntax::Arm],
        matched: Type,
    ) {
        let (Some(index), Some(first)) = (&self.project.symbols, arms.first()) else {
            return;
        };
        if index
            .lock()
            .expect("symbol index lock poisoned")
            .completion
            .is_some()
        {
            return;
        }
        let source = &self.project.sources[self.file];
        let subject_end = subject.span().end;
        let Some(gap) = source.text.get(subject_end..first.name.offset) else {
            return;
        };
        if !syntax::lex(gap).is_ok_and(|tokens| tokens.len() == 2 && tokens[0].text == "{") {
            return;
        }
        let starts: Vec<_> = arms.iter().map(|arm| arm.name.offset).collect();
        if !starts.windows(2).all(|pair| pair[0] < pair[1]) {
            return;
        }
        let mut receivers = std::collections::BTreeMap::new();
        if let Type::Aggregate(key) = matched
            && let crate::aggregate::Shape::Enumeration {
                kind: crate::aggregate::EnumerationKind::Declared,
                ..
            } = self.types.get(key)
            && let Some((owner, name)) = self.types.name(matched).rsplit_once("::")
        {
            let names = std::iter::once(name.to_owned()).chain(
                source
                    .imports
                    .iter()
                    .filter(|(_, module)| module.as_str() == owner)
                    .map(|(alias, _)| format!("{alias}.{name}")),
            );
            for spelling in names {
                let token = Token {
                    text: spelling,
                    offset: first.name.offset,
                    end: first.name.offset,
                };
                if let Some(items) = self.resolved_enum_completions(&token, matched) {
                    receivers.insert(token.text, items);
                }
            }
        }
        index
            .lock()
            .expect("symbol index lock poisoned")
            .record_match_completion(
                &source.path,
                first.name.offset,
                MatchCompletion {
                    arms: starts,
                    receivers,
                },
            );
    }

    pub(super) fn complete_pattern(&mut self, token: &Token, matched: Type) {
        let Some(index) = &self.project.symbols else {
            return;
        };
        if index
            .lock()
            .expect("symbol index lock poisoned")
            .completion
            .is_some()
        {
            self.complete_expression(&syntax::Expression {
                token: token.clone(),
                kind: E::Name,
            });
            return;
        }
        let Some((name, member)) = self.project.variant_components(self.file, token) else {
            return;
        };
        let completion =
            self.resolved_enum_completions(&name, matched)
                .map(|items| PatternCompletion {
                    end: member.end,
                    items,
                });
        index
            .lock()
            .expect("symbol index lock poisoned")
            .record_pattern_completion(
                &self.project.sources[self.file].path,
                member.offset,
                completion,
            );
    }

    fn resolved_enum_completions(
        &mut self,
        name: &Token,
        matched: Type,
    ) -> Option<Vec<Completion>> {
        if self.types.named(self.project, self.file, name).ok()? != matched {
            return None;
        }
        let variants = self.types.variants(matched, name).ok()?;
        let root = name
            .text
            .split('.')
            .next()
            .expect("qualified receiver has a name");
        if self
            .lookup(&Token {
                text: root.into(),
                ..name.clone()
            })
            .is_some()
        {
            return None;
        }
        let mut items = std::collections::BTreeMap::new();
        self.complete_type_members(matched, &name.text, variants, &mut |label, detail, kind| {
            if !label.contains('$') {
                items.entry(label.clone()).or_insert(Completion {
                    label,
                    detail,
                    kind,
                });
            }
        });
        Some(items.into_values().collect())
    }

    pub(super) fn complete_expression(&mut self, value: &syntax::Expression) {
        let Some(index) = &self.project.symbols else {
            return;
        };
        let callee = match &value.kind {
            E::Call(callee, _) => callee,
            _ => value,
        };
        let (token, base) = match &callee.kind {
            E::Name => (&callee.token, None),
            E::Field(base, token) => (token, Some(base.as_ref())),
            _ => return,
        };
        let source = &self.project.sources[self.file];
        let cursor = index
            .lock()
            .unwrap()
            .completion
            .as_ref()
            .filter(|(path, offset)| {
                path == &source.path && token.offset <= *offset && *offset < token.end
            })
            .map(|(_, offset)| *offset);
        let Some(cursor) = cursor else {
            return;
        };
        let index = index.clone();
        let mut items = std::collections::BTreeMap::new();
        let mut add = |label: String, detail: String, kind| {
            if !label.contains('$') {
                items.entry(label.clone()).or_insert(Completion {
                    label,
                    detail,
                    kind,
                });
            }
        };
        if let Some(base) = base {
            if let Ok(receiver) = self.expression(base) {
                self.complete_receiver(receiver.ty, token, &mut add);
                index
                    .lock()
                    .expect("symbol index lock poisoned")
                    .completions
                    .extend(items);
            }
            return;
        }
        let prefix = receiver_prefix(token, &source.text, cursor);
        if let Some(prefix) = prefix {
            let value_root = self
                .lookup(&Token {
                    text: prefix.split('.').next().unwrap_or(prefix).into(),
                    ..token.clone()
                })
                .is_some();
            let enum_name = Token {
                text: prefix.into(),
                offset: token.offset,
                end: token.offset + prefix.len(),
            };
            if !value_root && let Ok(ty) = self.types.named(self.project, self.file, &enum_name) {
                let variants = self.types.variants(ty, &enum_name).unwrap_or_default();
                if self.complete_type_members(ty, prefix, variants, &mut add) {
                    index
                        .lock()
                        .expect("symbol index lock poisoned")
                        .completions
                        .extend(items);
                    return;
                }
            }
            let components = prefix.split('.').count();
            let receiver = syntax::Expression {
                kind: E::Name,
                token: Token {
                    text: prefix.into(),
                    offset: token.offset,
                    end: self
                        .project
                        .source_component(self.file, token, components - 1)
                        .map_or(token.end, |t| t.end),
                },
            };
            if let Ok(place) = self.place(&receiver) {
                self.complete_receiver(place.expression.ty, token, &mut add);
                index
                    .lock()
                    .expect("symbol index lock poisoned")
                    .completions
                    .extend(items);
                return;
            }
            if value_root {
                return;
            }
        } else {
            for scope in self.scopes.iter().rev() {
                for (name, binding) in scope {
                    add(
                        name.clone(),
                        self.project.display_type(&self.types.name(binding.ty)),
                        SymbolKind::Variable,
                    );
                }
            }
            for import in &self.project.sources[self.file].unit.imports {
                add(
                    import.alias.text.clone(),
                    "module".into(),
                    SymbolKind::Module,
                );
            }
        }
        for (name, signature) in self.signatures {
            let label = match prefix {
                Some(prefix) => name.strip_prefix(&format!("{prefix}.")),
                None => (!name.contains('.')).then_some(name.as_str()),
            };
            if let Some(label) = label {
                let parameters = signature
                    .parameters
                    .iter()
                    .map(|ty| self.types.name(*ty))
                    .collect::<Vec<_>>();
                let detail = self.project.function_detail(
                    signature.file,
                    signature.offset,
                    &parameters,
                    &self.types.name(signature.result),
                );
                let mut short_name = false;
                if prefix.is_some_and(|prefix| {
                    self.project.sources[self.file]
                        .unit
                        .cpp_imports
                        .iter()
                        .any(|import| import.alias.text == prefix)
                }) && self
                    .project
                    .cpp_origins
                    .contains_key(&(signature.file, label.to_owned()))
                {
                    if let Some(class) = label.strip_suffix("_new").filter(|class| {
                        self.project.sources[signature.file]
                            .unit
                            .records
                            .iter()
                            .any(|record| record.name.text == *class)
                    }) {
                        add(class.into(), detail.clone(), SymbolKind::Function);
                        short_name = true;
                    }
                    if label.strip_suffix("_release").is_some_and(|class| {
                        self.project.sources[signature.file]
                            .unit
                            .records
                            .iter()
                            .any(|record| record.name.text == class)
                    }) {
                        add("destroy".into(), detail.clone(), SymbolKind::Function);
                        short_name = true;
                    }
                    if signature
                        .parameters
                        .first()
                        .is_some_and(|parameter| self.types.reference_parts(*parameter).is_some())
                        && let Some(member) = self.cpp_member_label(signature.file, label)
                    {
                        add(member.to_owned(), detail.clone(), SymbolKind::Function);
                        short_name = true;
                    }
                }
                if !short_name {
                    add(label.into(), detail, SymbolKind::Function);
                }
            }
        }
        for (owner, name, visibility) in
            &index.lock().expect("symbol index lock poisoned").templates
        {
            let qualified = prefix.map_or_else(
                || name.text.clone(),
                |prefix| format!("{prefix}.{}", name.text),
            );
            if crate::project::visible(
                self.project,
                self.file,
                *owner,
                name,
                *visibility,
                &qualified,
            ) {
                add(
                    name.text.clone(),
                    format!("generic fn {}", name.text),
                    SymbolKind::Function,
                );
            }
        }
        for (owner, source) in self.project.sources.iter().enumerate() {
            let declarations = source
                .unit
                .records
                .iter()
                .map(|item| (&item.name, item.visibility, SymbolKind::Record))
                .chain(
                    source
                        .unit
                        .enumerations
                        .iter()
                        .map(|item| (&item.name, item.visibility, SymbolKind::Enumeration)),
                )
                .chain(
                    source
                        .unit
                        .interfaces
                        .iter()
                        .map(|item| (&item.name, item.visibility, SymbolKind::Interface)),
                )
                .chain(
                    source
                        .unit
                        .statics
                        .iter()
                        .map(|item| (&item.name, item.visibility, SymbolKind::Static)),
                )
                .chain(
                    source
                        .unit
                        .constants
                        .iter()
                        .map(|item| (&item.name, item.visibility, SymbolKind::Static)),
                );
            for (name, visibility, kind) in declarations {
                let qualified = prefix.map_or_else(
                    || name.text.clone(),
                    |prefix| format!("{prefix}.{}", name.text),
                );
                if crate::project::visible(
                    self.project,
                    self.file,
                    owner,
                    name,
                    visibility,
                    &qualified,
                ) {
                    let detail = source
                        .unit
                        .constants
                        .iter()
                        .find(|constant| {
                            constant.name.offset == name.offset
                                && constant.pointer_sentinel.is_some()
                        })
                        .map_or_else(
                            || name.text.clone(),
                            |constant| self.project.c_constant_detail(owner, constant),
                        );
                    add(name.text.clone(), detail, kind);
                }
            }
        }
        index
            .lock()
            .expect("symbol index lock poisoned")
            .completions
            .extend(items);
    }

    fn complete_type_members(
        &self,
        ty: Type,
        prefix: &str,
        variants: &[crate::aggregate::Variant],
        add: &mut impl FnMut(String, String, SymbolKind),
    ) -> bool {
        for variant in variants {
            add(
                variant.name.clone(),
                format!("{prefix}.{}", variant.name),
                SymbolKind::Enumeration,
            );
        }
        let mut found = !variants.is_empty();
        for method in self.methods.iter().filter(|method| {
            method.interface.is_none() && method.receiver == ty && !method.has_receiver
        }) {
            found = true;
            add(method.name.clone(), "method".into(), SymbolKind::Function);
        }
        found
    }

    fn complete_receiver(
        &self,
        mut ty: Type,
        token: &Token,
        add: &mut impl FnMut(String, String, SymbolKind),
    ) {
        while let Type::Aggregate(key) = ty
            && let crate::aggregate::Shape::Reference { inner, .. } = self.types.get(key)
        {
            ty = *inner;
        }
        if let Some((ok, err)) = self.types.result_parts(ty) {
            let ok = self.project.display_type(&self.types.name(ok));
            let err = if err == Type::Void {
                String::new()
            } else {
                self.project.display_type(&self.types.name(err))
            };
            add(
                "map_err".into(),
                format!("fn map_err(self, mapper: fn({err}) -> E) -> Result<{ok}, E>"),
                SymbolKind::Function,
            );
        }
        if let Type::Aggregate(key) = ty
            && let crate::aggregate::Shape::Record { fields, .. } = self.types.get(key)
        {
            for field in fields {
                let name = Token {
                    text: field.name.clone(),
                    ..token.clone()
                };
                if self.types.field(self.project, self.file, ty, &name).is_ok() {
                    add(
                        field.name.clone(),
                        self.project.display_type(&self.types.name(field.ty)),
                        SymbolKind::Field,
                    );
                }
            }
        }
        for method in self
            .methods
            .iter()
            .filter(|method| method.receiver == ty && method.has_receiver)
        {
            add(method.name.clone(), "method".into(), SymbolKind::Function);
        }
    }
}

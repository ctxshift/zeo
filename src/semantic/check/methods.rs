use super::*;

impl Checker<'_> {
    fn receiver_type(&mut self, expression: &syntax::Expression) -> Option<Type> {
        let ty = match &expression.kind {
            E::Borrow { inner, .. } | E::Move(inner) => return self.receiver_type(inner),
            E::Record(name, _) => self.types.resolve(self.project, self.file, name).ok()?,
            E::Call(callee, _) if self.member(callee).is_some() => {
                let (receiver, name) = self.member(callee)?;
                let receiver = self.receiver_type(&receiver)?;
                let candidates = self.method_candidates(receiver, |method| method.name == name);
                if candidates.len() != 1 {
                    return None;
                }
                self.signatures.get(&candidates[0].target.1)?.result
            }
            _ => self.hint(expression)?,
        };
        if let Type::Aggregate(key) = ty
            && let crate::aggregate::Shape::Reference { inner, .. } = self.types.get(key)
        {
            Some(*inner)
        } else {
            Some(ty)
        }
    }

    fn method_candidates(
        &self,
        receiver: Type,
        matches: impl Fn(&syntax::Method) -> bool,
    ) -> Vec<syntax::Method> {
        let mut candidates: Vec<_> = self
            .methods
            .iter()
            .filter(|method| method.receiver == receiver && matches(method))
            .cloned()
            .collect();
        candidates.sort_by(|a, b| a.target.cmp(&b.target));
        candidates.dedup_by(|a, b| a.target == b.target);
        candidates
    }

    pub(super) fn operator_call(
        &mut self,
        expression: &syntax::Expression,
    ) -> Result<Option<syntax::Expression>> {
        let E::Binary(left, right) = &expression.kind else {
            return Ok(None);
        };
        if expression.token.text != "+" {
            return Ok(None);
        }
        let Some(ty) = self.receiver_type(left) else {
            return Ok(None);
        };
        if matches!(ty, Type::Bool | Type::Integer(_) | Type::Float(_)) {
            return Ok(None);
        }
        let candidates =
            self.method_candidates(ty, |method| method.operator.as_deref() == Some("+"));
        if candidates.is_empty() {
            return Ok(None);
        }
        if candidates.len() != 1 {
            return Err(Diagnostic::new(
                expression.token.offset,
                "ambiguous Add interface; call the qualified interface method",
            ));
        }
        Ok(Some(self.direct_call(
            &candidates[0],
            &expression.token,
            vec![left.as_ref().clone(), right.as_ref().clone()],
            false,
        )))
    }

    fn direct_call(
        &mut self,
        selected: &syntax::Method,
        token: &Token,
        arguments: Vec<syntax::Expression>,
        receiver: bool,
    ) -> syntax::Expression {
        if let Some(method) = &selected.binding {
            self.dispatch_bindings.insert(
                (self.file, token.offset),
                DispatchBinding {
                    method: method.clone(),
                    receiver,
                },
            );
        }
        syntax::Expression {
            token: token.clone(),
            kind: E::Call(
                Box::new(syntax::Expression {
                    token: Token {
                        text: selected.target.1.clone(),
                        ..token.clone()
                    },
                    kind: E::Name,
                }),
                arguments,
            ),
        }
    }
    pub(super) fn member(
        &self,
        callee: &syntax::Expression,
    ) -> Option<(syntax::Expression, String)> {
        match &callee.kind {
            E::Field(receiver, name) => Some((receiver.as_ref().clone(), name.text.clone())),
            E::Name => {
                let (receiver, name) = callee.token.text.rsplit_once('.')?;
                self.lookup(&Token {
                    text: receiver.split('.').next()?.into(),
                    ..callee.token.clone()
                })?;
                Some((
                    syntax::Expression {
                        token: Token {
                            text: receiver.into(),
                            ..callee.token.clone()
                        },
                        kind: E::Name,
                    },
                    name.into(),
                ))
            }
            _ => None,
        }
    }

    pub(super) fn method_call(
        &mut self,
        expression: &syntax::Expression,
    ) -> Result<Option<syntax::Expression>> {
        let E::Call(callee, arguments) = &expression.kind else {
            return Ok(None);
        };
        let Some((receiver, name)) = self.member(callee) else {
            return Ok(None);
        };
        let ty = self.receiver_type(&receiver).ok_or_else(|| {
            Diagnostic::new(callee.token.offset, "method receiver needs a known type")
        })?;
        let candidates = self.method_candidates(ty, |method| method.name == name);
        if candidates.len() != 1 {
            return Err(Diagnostic::new(
                callee.token.offset,
                if candidates.is_empty() {
                    format!("no visible interface method '{name}' for this receiver")
                } else {
                    format!("ambiguous interface method '{name}'; qualify the interface explicitly")
                },
            ));
        }
        let mut arguments = arguments.clone();
        arguments.insert(0, receiver);
        Ok(Some(self.direct_call(
            &candidates[0],
            &expression.token,
            arguments,
            true,
        )))
    }

    pub(super) fn cpp_method_call(
        &mut self,
        expression: &syntax::Expression,
    ) -> Result<Option<syntax::Expression>> {
        let E::Call(callee, arguments) = &expression.kind else {
            return Ok(None);
        };
        let Some((alias, method)) = callee.token.text.split_once('.') else {
            return Ok(None);
        };
        if !matches!(callee.kind, E::Name)
            || !self.project.sources[self.file]
                .unit
                .cpp_imports
                .iter()
                .any(|import| import.alias.text == alias)
        {
            return Ok(None);
        }
        let direct = self.signatures.contains_key(&callee.token.text);
        let prefix = format!("{alias}.");
        let rewrite = |name: String| syntax::Expression {
            token: expression.token.clone(),
            kind: E::Call(
                Box::new(syntax::Expression {
                    token: Token {
                        text: name,
                        ..callee.token.clone()
                    },
                    kind: E::Name,
                }),
                arguments.clone(),
            ),
        };
        let constructor = format!("{alias}.{method}_new");
        if let Some(signature) = self.signatures.get(&constructor)
            && self
                .project
                .cpp_origins
                .contains_key(&(signature.file, constructor[prefix.len()..].to_owned()))
            && self.project.sources[signature.file]
                .unit
                .records
                .iter()
                .any(|record| record.name.text == method)
        {
            if direct {
                return Err(Diagnostic::new(
                    callee.token.offset,
                    format!(
                        "ambiguous C++ call '{method}': a function and a class constructor match"
                    ),
                ));
            }
            return Ok(Some(rewrite(constructor)));
        }
        if method == "destroy" && !direct {
            let owner = arguments.first().ok_or_else(|| {
                Diagnostic::new(
                    callee.token.offset,
                    "C++ destroy needs an owned class value",
                )
            })?;
            let owner_type = self.receiver_type(owner).ok_or_else(|| {
                Diagnostic::new(owner.token.offset, "C++ destroy needs a known owner type")
            })?;
            let candidates = self
                .signatures
                .iter()
                .filter(|(name, signature)| {
                    name.starts_with(&prefix)
                        && name.ends_with("_release")
                        && self
                            .project
                            .cpp_origins
                            .contains_key(&(signature.file, name[prefix.len()..].to_owned()))
                        && self.project.sources[signature.file]
                            .unit
                            .records
                            .iter()
                            .any(|record| {
                                name[prefix.len()..].strip_suffix("_release")
                                    == Some(record.name.text.as_str())
                            })
                        && signature.parameters.first() == Some(&owner_type)
                })
                .map(|(name, _)| name.clone())
                .collect::<Vec<_>>();
            return match candidates.as_slice() {
                [name] => Ok(Some(rewrite(name.clone()))),
                [] => Err(Diagnostic::new(
                    owner.token.offset,
                    "no imported C++ class matches this destroy owner",
                )),
                _ => Err(Diagnostic::new(
                    callee.token.offset,
                    "ambiguous C++ destroy owner type",
                )),
            };
        }
        let suffix = format!("_{method}");
        let methods = self
            .signatures
            .iter()
            .filter(|(name, signature)| {
                name.starts_with(&prefix)
                    && name.ends_with(&suffix)
                    && self
                        .project
                        .cpp_origins
                        .contains_key(&(signature.file, name[prefix.len()..].to_owned()))
                    && signature.parameters.first().is_some_and(|parameter| {
                        if let Type::Aggregate(key) = parameter
                            && let crate::aggregate::Shape::Reference { .. } = self.types.get(*key)
                        {
                            true
                        } else {
                            false
                        }
                    })
            })
            .collect::<Vec<_>>();
        if methods.is_empty() {
            return Ok(None);
        }
        if direct && arguments.is_empty() {
            return Ok(None);
        }
        let receiver = arguments.first().ok_or_else(|| {
            Diagnostic::new(
                callee.token.offset,
                format!("C++ method '{method}' needs a borrowed owner as its first argument"),
            )
        })?;
        let Some(receiver_type) = self.receiver_type(receiver) else {
            if direct {
                return Ok(None);
            }
            return Err(Diagnostic::new(
                receiver.token.offset,
                format!("no imported C++ method '{method}' for this receiver type"),
            ));
        };
        let mut candidates = methods
            .into_iter()
            .filter_map(|(name, signature)| {
                let Type::Aggregate(key) = signature.parameters[0] else {
                    return None;
                };
                let crate::aggregate::Shape::Reference { inner, .. } = self.types.get(key) else {
                    return None;
                };
                (*inner == receiver_type).then(|| name.clone())
            })
            .collect::<Vec<_>>();
        if candidates.len() > 1 {
            return Err(Diagnostic::new(
                callee.token.offset,
                format!("ambiguous C++ method '{method}'; use the generated class-qualified name"),
            ));
        }
        if direct && !candidates.is_empty() {
            return Err(Diagnostic::new(
                callee.token.offset,
                format!(
                    "ambiguous C++ call '{method}': a free function and a method match; use the generated class-qualified method name or rename the free-function import"
                ),
            ));
        }
        let Some(name) = candidates.pop() else {
            if direct {
                return Ok(None);
            }
            return Err(Diagnostic::new(
                receiver.token.offset,
                format!("no imported C++ method '{method}' for this receiver type"),
            ));
        };
        Ok(Some(rewrite(name)))
    }
}

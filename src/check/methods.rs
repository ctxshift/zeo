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
}

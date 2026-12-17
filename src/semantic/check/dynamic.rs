use super::{
    Checker, Diagnostic, E, Expression, ExpressionKind, Result, Token, Type, borrow, syntax,
};
use std::collections::BTreeSet;

impl Checker<'_> {
    pub(super) fn dynamic_view(
        &mut self,
        name: &Token,
        arguments: &[syntax::Expression],
    ) -> Result<Expression> {
        let [argument] = arguments else {
            return Err(Diagnostic::new(
                name.offset,
                "dyn requires one checked reference",
            ));
        };
        let data = self.expression(argument)?;
        let (concrete, mutable) = self.types.reference_parts(data.ty).ok_or_else(|| {
            Diagnostic::new(
                name.offset,
                "dyn requires a shared or exclusive checked reference",
            )
        })?;
        let (ty, methods, _) = self.resolve_runtime_view(name, concrete, mutable)?;
        let loan = self
            .reference_origin(&data)
            .ok_or_else(|| Diagnostic::new(name.offset, "runtime view needs a live borrow"))?;
        Ok(self.attach_loan(
            Expression {
                source_offset: None,
                ty,
                kind: ExpressionKind::View {
                    data: Box::new(data),
                    methods,
                },
            },
            loan,
        ))
    }

    pub(super) fn dynamic_call(
        &mut self,
        value: &syntax::Expression,
    ) -> Result<Option<Expression>> {
        let E::Call(callee, arguments) = &value.kind else {
            return Ok(None);
        };
        let Some((receiver, name)) = self.member(callee) else {
            return Ok(None);
        };
        let Some(ty) = self.hint(&receiver) else {
            return Ok(None);
        };
        let Some(view) = self.types.view(ty) else {
            return Ok(None);
        };
        let Some((slot, method)) = view
            .methods
            .iter()
            .enumerate()
            .find(|(_, m)| m.name == name)
        else {
            return Err(Diagnostic::new(
                callee.token.offset,
                "method is static-only or unavailable on this runtime view; associated constants require an explicit accessor method",
            ));
        };
        let method = method.clone();
        if arguments.len() != method.parameters.len() {
            return Err(Diagnostic::new(
                value.token.offset,
                "wrong runtime method argument count",
            ));
        }
        let place = self.place(&receiver)?;
        self.check_place_read(&place, receiver.token.offset)?;
        if let Some(view_loan) = self.reference_origin(&place.expression) {
            let access = if method.mutable {
                borrow::Access::Write
            } else {
                borrow::Access::Read
            };
            self.check_access(
                &view_loan.origins,
                Some(&view_loan),
                access,
                receiver.token.offset,
            )?;
        }
        let storage_loan = self.new_loan(self.place_origins(&place), false, BTreeSet::default());
        self.temporary_loans.push(storage_loan);
        let view = place.expression;
        if let Some(loan) = self.reference_origin(&view) {
            self.temporary_loans.push(loan);
        }
        let checked = self.call_arguments(arguments, &method.parameters, Some(&view), None)?;
        let call = Expression {
            source_offset: None,
            ty: method.result,
            kind: ExpressionKind::DynamicCall {
                view: Box::new(view),
                slot,
                arguments: checked,
            },
        };
        Ok(Some(self.reference_value(call)?))
    }
}

impl Checker<'_> {
    pub(super) fn owned_dynamic_view(
        &mut self,
        name: &Token,
        arguments: &[syntax::Expression],
    ) -> Result<Expression> {
        let [argument] = arguments else {
            return Err(Diagnostic::new(
                name.offset,
                "dyn own requires one moved RegionOwner",
            ));
        };
        let data = self.expression(argument)?;
        let Some((crate::memory::objects::Kind::Owner, concrete)) =
            self.types.object_parts(data.ty)
        else {
            return Err(Diagnostic::new(
                name.offset,
                "dyn own requires explicit RegionOwner storage",
            ));
        };
        let (view, methods, release) = self.resolve_runtime_view(name, concrete, false)?;
        let release = release.ok_or_else(|| {
            Diagnostic::new(
                name.offset,
                "owned interface requires release(value: Self) -> void",
            )
        })?;
        let ty = self.types.own_view(view);
        let loan = self
            .reference_origin(&data)
            .ok_or_else(|| Diagnostic::new(name.offset, "owned view requires live storage"))?;
        Ok(self.attach_loan(
            Expression {
                source_offset: None,
                ty,
                kind: ExpressionKind::OwnView {
                    data: Box::new(data),
                    view,
                    methods,
                    release,
                },
            },
            loan,
        ))
    }

    pub(super) fn owned_view_operation(
        &mut self,
        operation: &str,
        arguments: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        let [argument] = arguments else {
            return Err(Diagnostic::new(
                token.offset,
                "view operation requires one argument",
            ));
        };
        let value = self.expression(argument)?;
        match operation {
            "release" if self.types.owned_view(value.ty).is_some() => Ok(Expression {
                source_offset: None,
                ty: Type::Void,
                kind: ExpressionKind::ReleaseView(Box::new(value)),
            }),
            "borrow" => {
                let Some((owner, false)) = self.types.reference_parts(value.ty) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "view.borrow requires a shared OwnedView reference",
                    ));
                };
                let ty = self.types.owned_view(owner).ok_or_else(|| {
                    Diagnostic::new(token.offset, "view.borrow requires an OwnedView")
                })?;
                let mut loan = self.reference_origin(&value).ok_or_else(|| {
                    Diagnostic::new(token.offset, "view.borrow requires a live owner")
                })?;
                for origin in &mut loan.origins {
                    origin.opaque = true;
                }
                Ok(self.attach_loan(
                    Expression {
                        source_offset: None,
                        ty,
                        kind: ExpressionKind::BorrowView(Box::new(value)),
                    },
                    loan,
                ))
            }
            _ => Err(Diagnostic::new(
                token.offset,
                "unsupported owned view operation or operand",
            )),
        }
    }
}

impl Checker<'_> {
    fn resolve_runtime_view(
        &mut self,
        name: &Token,
        concrete: Type,
        mutable: bool,
    ) -> Result<(Type, Vec<usize>, Option<usize>)> {
        let (owner, interface) = crate::dynamic::interface(self.project, self.file, name)?;
        let implementation = self.project.sources[self.file]
            .unit
            .runtime_implementations
            .iter()
            .find(|implementation| {
                implementation.interface_file == owner
                    && implementation.interface_name == interface.name.text
                    && implementation.concrete == concrete
            })
            .ok_or_else(|| {
                Diagnostic::new(name.offset, "type does not implement the runtime interface")
            })?;
        let ty = self.types.runtime_view(
            self.project,
            owner,
            interface,
            implementation.associated.clone(),
            mutable,
            name,
        )?;
        let methods = self
            .types
            .view(ty)
            .unwrap()
            .methods
            .iter()
            .map(|method| {
                let target = &implementation.methods[&method.name];
                self.signatures
                    .get(&target.1)
                    .map(|signature| signature.id)
                    .ok_or_else(|| {
                        Diagnostic::new(name.offset, "runtime implementation method is unavailable")
                    })
            })
            .collect::<Result<Vec<_>>>()?;
        let release = implementation
            .methods
            .get("release")
            .and_then(|target| self.signatures.get(&target.1))
            .filter(|signature| {
                signature.parameters == [concrete] && signature.result == Type::Void
            })
            .map(|signature| signature.id);
        Ok((ty, methods, release))
    }
}

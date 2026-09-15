use super::*;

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
        let loan = self
            .reference_origin(&data)
            .ok_or_else(|| Diagnostic::new(name.offset, "runtime view needs a live borrow"))?;
        Ok(self.attach_loan(
            Expression {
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
        let storage_loan = self.new_loan(self.place_origins(&place), false, Default::default());
        self.temporary_loans.push(storage_loan);
        let view = place.expression;
        if let Some(loan) = self.reference_origin(&view) {
            self.temporary_loans.push(loan);
        }
        let mut checked = Vec::new();
        for (argument, ty) in arguments.iter().zip(&method.parameters) {
            let value = self.expression_with(argument, Some(*ty))?;
            self.require(value.ty, *ty, argument.span())?;
            checked.push(value);
        }
        Ok(Some(Expression {
            ty: method.result,
            kind: ExpressionKind::DynamicCall {
                view: Box::new(view),
                slot,
                arguments: checked,
            },
        }))
    }
}

use super::*;

// Local IDs grow from zero; static bindings occupy the opposite end of
// the ID space and never participate in local initialization or cleanup.
pub(super) fn binding_id(index: usize) -> usize {
    usize::MAX - index
}

impl Checker<'_> {
    pub(super) fn static_index(&self, binding: usize) -> Option<usize> {
        let index = usize::MAX - binding;
        (index < self.statics.len()).then_some(index)
    }
    pub(super) fn static_binding(&self, id: usize) -> Option<Binding> {
        self.statics.get(id).map(|value| Binding {
            id: binding_id(id),
            ty: value.ty,
            mutable: value.mutable,
            offset: value.offset,
            type_offset: value.offset,
        })
    }

    pub(super) fn static_name<'a>(&self, name: &'a str) -> Option<(usize, Vec<&'a str>)> {
        let first = name.split('.').next()?;
        if self.scopes.iter().any(|scope| scope.contains_key(first)) {
            return None;
        }
        let source = &self.project.sources[self.file];
        let mut found = None;
        for (id, value) in self.statics.iter().enumerate() {
            let owner = &self.project.sources[value.file];
            let visible = if owner.module == source.module
                && (value.visibility != Visibility::Private || value.file == self.file)
            {
                Some(value.name.clone())
            } else if value.visibility == Visibility::Public {
                source
                    .imports
                    .get(first)
                    .filter(|module| **module == owner.module)
                    .map(|_| format!("{first}.{}", value.name))
            } else {
                None
            };
            if let Some(visible) = visible {
                let fields = if name == visible {
                    Some(Vec::new())
                } else {
                    name.strip_prefix(&format!("{visible}."))
                        .map(|rest| rest.split('.').collect())
                };
                if let Some(fields) = fields
                    && (found.is_none() || value.visibility == Visibility::Private)
                {
                    found = Some((id, fields));
                }
            }
        }
        found
    }

    pub(super) fn static_place(&self, value: &syntax::Expression) -> Result<Option<Place>> {
        let Some((id, fields)) = self.static_name(&value.token.text) else {
            return Ok(None);
        };
        let binding = self.static_binding(id).unwrap();
        if binding.mutable && self.unsafe_depth == 0 {
            return Err(Diagnostic::new(
                value.token.offset,
                "raw mutable-static access requires unsafe; uphold synchronization and aliasing contracts",
            ));
        }
        let mut expression = Expression {
            ty: binding.ty,
            kind: ExpressionKind::Static(id),
        };
        let mut path = Vec::new();
        for name in fields {
            let (index, ty) = self.types.field(
                self.project,
                self.file,
                expression.ty,
                &Token {
                    text: name.into(),
                    ..value.token.clone()
                },
            )?;
            path.push(index);
            expression = Expression {
                ty,
                kind: ExpressionKind::Field(Box::new(expression), index),
            };
        }
        Ok(Some(Place {
            expression,
            binding,
            path,
            dynamic: false,
            borrowed: None,
        }))
    }
}

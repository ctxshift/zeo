use super::{
    Binding, Checker, Diagnostic, Expression, ExpressionKind, Place, Result, Token, Visibility,
    syntax,
};

// Local IDs grow from zero; static bindings occupy the opposite end of
// the ID space and never participate in local initialization or cleanup.
pub(super) const NO_BINDING: usize = usize::MAX;

pub(super) fn binding_id(index: usize) -> usize {
    NO_BINDING - 1 - index
}

impl Checker<'_> {
    pub(super) fn static_index(&self, binding: usize) -> Option<usize> {
        if binding == NO_BINDING {
            return None;
        }
        let index = NO_BINDING - 1 - binding;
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
        let prefix_length =
            value.token.text.len() - fields.iter().map(|field| field.len() + 1).sum::<usize>();
        if self.project.symbols.is_some() {
            let item = &self.statics[id];
            let prefix_end = self
                .project
                .source_component(
                    self.file,
                    &value.token,
                    value.token.text[..prefix_length].split('.').count() - 1,
                )
                .map_or(value.token.offset + prefix_length, |token| token.end);
            self.project.record_symbol(
                self.file,
                &Token {
                    text: value.token.text[..prefix_length].into(),
                    offset: value.token.offset,
                    end: prefix_end,
                },
                (
                    item.file,
                    &self.project.source_token(item.file, item.offset),
                ),
                crate::symbols::SymbolKind::Static,
                self.project.display_type(&self.types.name(item.ty)),
            );
        }
        if binding.mutable && self.unsafe_depth == 0 {
            return Err(Diagnostic::new(
                value.token.offset,
                "raw mutable-static access requires unsafe; uphold synchronization and aliasing contracts",
            ));
        }
        let mut expression = Expression {
            source_offset: None,
            ty: binding.ty,
            kind: ExpressionKind::Static(id),
        };
        let mut path = Vec::new();
        let components = value.token.text[..prefix_length].split('.').count();
        for (component, name) in fields.into_iter().enumerate() {
            let (index, ty) = self
                .types
                .field(
                    self.project,
                    self.file,
                    expression.ty,
                    &self
                        .project
                        .source_component(self.file, &value.token, components + component)
                        .unwrap_or_else(|| Token {
                            text: name.into(),
                            ..value.token.clone()
                        }),
                )
                .map_err(|mut error| {
                    error.offset = value.token.offset;
                    error
                })?;
            path.push(index);
            expression = Expression {
                source_offset: None,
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

use super::*;

impl Emitter<'_> {
    pub(super) fn statics(&mut self, features: &Features, members: &[usize]) {
        for id in &features.statics {
            let value = &self.program.statics[*id];
            let qualifier =
                if !value.mutable && crate::statics::frozen(&self.program.types, value.ty) {
                    "const "
                } else {
                    ""
                };
            let declaration = format!("{qualifier}{} {}", c_type(value.ty), value.symbol);
            if members.contains(&value.initializer) {
                let S::Return {
                    value: Some(initializer),
                    ..
                } = &self.program.functions[value.initializer].body[0]
                else {
                    unreachable!()
                };
                let initial = self.static_initial(initializer);
                self.line(&format!("{declaration} = {initial};"));
            } else {
                self.line(&format!("extern {declaration};"));
            }
        }
    }

    fn static_initial(&self, expression: &Expression) -> String {
        match &expression.kind {
            E::Bool(value) => value.to_string(),
            E::Integer(value) => {
                let Type::Integer(integer) = expression.ty else {
                    unreachable!()
                };
                integer.static_literal(value)
            }
            E::Float(bits) => {
                let Type::Float(format) = expression.ty else {
                    unreachable!()
                };
                if format.bits() == 32 {
                    format!("{:e}f", f32::from_bits(*bits as u32))
                } else {
                    format!("{:e}", f64::from_bits(*bits))
                }
            }
            E::Interior(_, args) => format!("{{ {} }}", self.static_initial(&args[0])),
            E::Aggregate(fields) => {
                let Type::Aggregate(key) = expression.ty else {
                    unreachable!()
                };
                if fields.is_empty() {
                    return "{0}".into();
                }
                let array = matches!(
                    self.program.types.get(key),
                    crate::aggregate::Shape::Array { .. }
                );
                let items = fields
                    .iter()
                    .map(|(index, value)| {
                        format!(
                            ".{} = {}",
                            if array {
                                format!("items[{index}]")
                            } else {
                                self.member(expression.ty, *index)
                            },
                            self.static_initial(value)
                        )
                    })
                    .collect::<Vec<_>>();
                format!("{{ {} }}", items.join(", "))
            }
            E::Repeat(value, count) => {
                if *count == 0 {
                    return "{0}".into();
                }
                let value = self.static_initial(value);
                format!("{{ {{ {} }} }}", vec![value; *count].join(", "))
            }
            E::Variant(tag, value) => format!(
                "{{ .tag = {tag}, .payload = {{ {} }} }}",
                value.as_ref().map_or_else(
                    || ".zeo_empty = 0".into(),
                    |value| format!(".v{tag} = {}", self.static_initial(value))
                )
            ),
            _ => unreachable!("static initializers finish during comptime"),
        }
    }
}

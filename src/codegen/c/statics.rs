use super::{E, Emitter, Expression, Features, S, Type, c_type};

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

    pub(super) fn static_initial(&self, expression: &Expression) -> String {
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
                static_float_literal(format, *bits)
            }
            E::PointerSentinel(0) => "NULL".into(),
            // C11 allows an integer constant cast directly to a pointer in a
            // static initializer. Runtime callback conversion uses memcpy.
            E::PointerSentinel(address) => {
                format!(
                    "(({})(uintptr_t)UINT64_C({address}))",
                    c_type(expression.ty)
                )
            }
            E::FunctionPointer(id) => format!("&{}", self.program.functions[*id].symbol),
            E::Interior(_, args) => format!("{{ {} }}", self.static_initial(&args[0])),
            E::Sync(crate::sync::Operation::SpinLock, args) => {
                if crate::statics::is_all_zero(&args[0]) {
                    "{0}".into()
                } else {
                    format!(
                        "{{ .state = {{ 0 }}, .value = {} }}",
                        self.static_initial(&args[0])
                    )
                }
            }
            E::Aggregate(fields) => {
                if self.program.types.is_transparent(expression.ty) {
                    return self.static_initial(&fields[0].1);
                }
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
                if *count == 0 || crate::statics::is_all_zero(value) {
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

fn static_float_literal(format: crate::arithmetic::float::Format, bits: u64) -> String {
    let frac_bits = format.fraction_bits();
    let bias = i32::try_from(format.exponent_bias()).expect("IEEE 754 exponent bias fits in i32");
    let total_bits = format.bits();
    let sign = if (bits >> (total_bits - 1)) != 0 {
        "-"
    } else {
        ""
    };
    let exp_mask = (1_u64 << (total_bits - 1 - frac_bits)) - 1;
    let exp_bits = (bits >> frac_bits) & exp_mask;
    let frac = bits & ((1_u64 << frac_bits) - 1);
    let suffix = if total_bits == 32 { "f" } else { "" };
    if exp_bits == exp_mask {
        if frac == 0 {
            return format!("{sign}INFINITY");
        }
        return if sign.is_empty() {
            "NAN".into()
        } else {
            "(-NAN)".into()
        };
    }
    let exp = i32::try_from(exp_bits).expect("IEEE 754 exponent fits in i32");
    if exp == 0 && frac == 0 {
        return format!("{sign}0x0p+0{suffix}");
    }
    // Format fraction bits as nibbles: f32 needs 6 hex digits (23 bits << 1),
    // f64 needs 13 hex digits (52 bits exact).
    let hex = if total_bits == 32 {
        format!("{:06x}", frac << 1)
    } else {
        format!("{frac:013x}")
    };
    if exp == 0 {
        format!("{sign}0x0.{hex}p{}{suffix}", 1 - bias)
    } else {
        format!("{sign}0x1.{hex}p{:+}{suffix}", exp - bias)
    }
}

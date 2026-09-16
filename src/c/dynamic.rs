use super::*;

#[derive(PartialEq, Eq)]
pub(super) struct Table {
    pub view: Type,
    pub methods: Vec<usize>,
}

impl Emitter<'_> {
    pub(super) fn table_name(&self, view: Type, methods: &[usize]) -> String {
        let symbols: Vec<_> = methods
            .iter()
            .map(|id| &self.program.functions[*id].symbol)
            .collect();
        format!(
            "zeo_dispatch_{}",
            crate::fingerprint::bytes(&serde_json::to_vec(&(view, symbols)).unwrap())
        )
    }

    pub(super) fn view_definition(&mut self, name: &str, view: &crate::dynamic::View) {
        let data = if view.mutable {
            "void *"
        } else {
            "const void *"
        };
        self.line("typedef struct {");
        if view.methods.is_empty() {
            self.line("unsigned char empty;");
        }
        for (slot, method) in view.methods.iter().enumerate() {
            let mut parameters = vec![data.to_owned()];
            parameters.extend(method.parameters.iter().map(|ty| c_type(*ty)));
            self.line(&format!(
                "{} (*m{slot})({});",
                c_type(method.result),
                parameters.join(", ")
            ));
        }
        self.line(&format!("}} {name}_table;"));
        self.line(&format!(
            "typedef struct {{ {data} data; const {name}_table *table; }} {name};"
        ));
    }

    pub(super) fn view_table(&mut self, table: &Table) {
        let name = self.table_name(table.view, &table.methods);
        let view = self.program.types.view(table.view).unwrap();
        for (slot, (method, target)) in view.methods.iter().zip(&table.methods).enumerate() {
            let function = &self.program.functions[*target];
            let mut parameters = vec![format!(
                "{} zeo_data",
                if view.mutable {
                    "void *"
                } else {
                    "const void *"
                }
            )];
            parameters.extend(
                method
                    .parameters
                    .iter()
                    .enumerate()
                    .map(|(i, ty)| format!("{} zeo_arg{i}", c_type(*ty))),
            );
            self.line(&format!(
                "static {} {name}_m{slot}({}) {{",
                c_type(method.result),
                parameters.join(", ")
            ));
            let mut arguments = vec![format!("({})zeo_data", c_type(function.parameters[0].1))];
            arguments.extend((0..method.parameters.len()).map(|i| format!("zeo_arg{i}")));
            self.line(&format!(
                "{}{}({});",
                if method.result == Type::Void {
                    ""
                } else {
                    "return "
                },
                function.symbol,
                arguments.join(", ")
            ));
            self.line("}");
        }
        let values = if table.methods.is_empty() {
            "0".into()
        } else {
            (0..table.methods.len())
                .map(|slot| format!("{name}_m{slot}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        self.line(&format!(
            "static const {}_table {name} = {{ {values} }};",
            c_type(table.view)
        ));
    }
}

impl Emitter<'_> {
    pub(super) fn release_name(&self, release: usize) -> String {
        format!(
            "zeo_release_{}",
            crate::fingerprint::bytes(self.program.functions[release].symbol.as_bytes())
        )
    }
    pub(super) fn view_release_adapter(&mut self, release: usize) {
        let function = &self.program.functions[release];
        let element = function.parameters[0].1;
        let storage = c_type(self.program.types.object_storage(element));
        self.line(&format!(
            "static void {}(void *zeo_slot) {{",
            self.release_name(release)
        ));
        self.line(&format!("{storage} *slot = ({storage} *)zeo_slot;"));
        self.line(&format!("{} value = slot->payload.value;", c_type(element)));
        self.line("slot->used = false; slot->payload.vacant = 0;");
        self.line(&format!("{}(value);", function.symbol));
        self.line("}");
    }
}

use super::Project;

impl Project {
    pub(crate) fn function_reference_token(
        &self,
        file: usize,
        offset: usize,
    ) -> crate::syntax::Token {
        let source = &self.sources[file];
        if source.cpp_generated {
            for implementation in &source.unit.implementations {
                if let Some(method) = implementation
                    .methods
                    .iter()
                    .find(|method| method.name.offset == offset)
                {
                    let export = format!("{}_{}", implementation.ty.token.text, method.name.text);
                    if self.cpp_origins.contains_key(&(file, export.clone()))
                        && let Some(function) = source
                            .unit
                            .functions
                            .iter()
                            .find(|function| function.name.text == export)
                    {
                        return function.name.clone();
                    }
                }
            }
        }
        self.source_token(file, offset)
    }

    pub(crate) fn c_constant_detail(
        &self,
        file: usize,
        constant: &crate::syntax::Constant,
    ) -> String {
        let declaration = &self.sources[file].text[constant.name.offset..constant.value.span().end];
        format!("const {declaration}")
    }

    pub(crate) fn display_type(&self, ty: &str) -> String {
        let mut display = ty.to_owned();
        let mut previous = None;
        for (file, _) in self.cpp_origins.keys() {
            if previous == Some(*file) {
                continue;
            }
            previous = Some(*file);
            let module = &self.sources[*file].module;
            display = display.replace(&format!("{module}::"), "");
            display = display.replace(&format!("{}::", module.rsplit(':').next().unwrap()), "");
        }
        display
    }

    pub(crate) fn function_detail(
        &self,
        file: usize,
        offset: usize,
        parameters: &[String],
        result: &str,
    ) -> String {
        let name = self.source_token(file, offset);
        let function = self.sources[file]
            .unit
            .functions
            .iter()
            .find(|function| function.name.offset == offset);
        let imported_cpp = self.cpp_origins.contains_key(&(file, name.text.clone()));
        let display_name = if imported_cpp {
            self.sources[file]
                .unit
                .records
                .iter()
                .filter_map(|record| {
                    name.text
                        .strip_prefix(&format!("{}_", record.name.text))
                        .map(|operation| (record, operation))
                })
                .max_by_key(|(record, _)| record.name.text.len())
                .map_or(name.text.as_str(), |(record, operation)| match operation {
                    "new" => record.name.text.as_str(),
                    "release" => "destroy",
                    _ => operation,
                })
        } else {
            name.text.as_str()
        };
        let parameters = parameters
            .iter()
            .enumerate()
            .map(|(index, ty)| {
                let ty = self.display_type(ty);
                function
                    .and_then(|function| function.parameters.get(index))
                    .map_or_else(|| ty.clone(), |(name, _)| format!("{}: {ty}", name.text))
            })
            .collect::<Vec<_>>()
            .join(", ");
        let result = self.display_type(result);
        format!("fn {display_name}({parameters}) -> {result}")
    }
}

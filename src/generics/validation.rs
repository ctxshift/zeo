use super::*;

impl Expansion {
    pub(super) fn validate_templates(&mut self) -> std::result::Result<(), Failure> {
        let mut abstracted = Self {
            project: self.project.clone(),
            types: self.types.clone(),
            templates: self.templates.clone(),
            interfaces: self.interfaces.clone(),
            implementations: self.implementations.clone(),
            specializations: HashMap::new(),
            abstract_mode: true,
            bindings: HashMap::new(),
        };
        for source in &mut abstracted.project.sources {
            for function in &mut source.unit.functions {
                function.signature_only = true;
            }
        }
        for (id, interface) in self.interfaces.iter().enumerate() {
            let file = interface.file;
            let result = (|| -> Result<()> {
                let identity = format!("interface_{id}");
                let ty = abstracted.opaque(file, &interface.declaration.name, &identity)?;
                abstracted.abstract_contract(id, &ty, &identity, true)?;
                Ok(())
            })();
            result.map_err(|e| self.project.sources[file].diagnostic(e))?;
        }
        for (id, (file, template)) in self.templates.iter().enumerate() {
            let result = (|| -> Result<()> {
                let mut env = Environment::default();
                let mut function = template.clone();
                let mut names = HashSet::new();
                for parameter in &template.generics {
                    let name = match parameter {
                        P::Type(name, _) | P::Value(name, _) => name,
                    };
                    if !names.insert(&name.text)
                        || template.parameters.iter().any(|(n, _)| n.text == name.text)
                    {
                        return Err(Diagnostic::new(name.offset, "duplicate generic parameter"));
                    }
                    match parameter {
                        P::Type(name, bounds) => {
                            let expression = abstracted.opaque(
                                *file,
                                name,
                                &format!("template_{id}_{}", name.text),
                            )?;
                            let TypeKind::Resolved(ty) = expression.kind else {
                                unreachable!()
                            };
                            env.types.insert(name.text.clone(), expression.clone());
                            if self.project.symbols.is_some() {
                                env.type_origins
                                    .insert(name.text.clone(), (*file, name.clone()));
                            }
                            for bound in bounds {
                                if bound.text == "AsyncTask" {
                                    let output = abstracted.opaque(
                                        *file,
                                        name,
                                        &format!("template_{id}_{}.Output", name.text),
                                    )?;
                                    let TypeKind::Resolved(result) = output.kind else {
                                        unreachable!()
                                    };
                                    let Type::Aggregate(task_key) = ty else {
                                        unreachable!()
                                    };
                                    abstracted.types.abstract_tasks.insert(
                                        task_key,
                                        crate::tasks::Task {
                                            function: format!("$abstract_task_{id}_{}", name.text),
                                            parameters: Vec::new(),
                                            result,
                                        },
                                    );
                                    env.types.insert(format!("{}.Output", name.text), output);
                                    continue;
                                }
                                let interface = abstracted.interface(*file, bound)?;
                                env.bounds.push((ty, interface));
                                let contract = abstracted.abstract_contract(
                                    interface,
                                    &expression,
                                    &format!("bound_{id}_{}_{interface}", name.text),
                                    false,
                                )?;
                                interfaces::merge_contract(&mut env, contract, &name.text, bound)?;
                            }
                        }
                        P::Value(name, ty) => {
                            if !matches!(
                                Type::parse(&ty.token, self.project.settings.pointer_bits),
                                Ok(Type::Bool | Type::Integer(_))
                            ) {
                                return Err(Diagnostic::new(
                                    ty.token.offset,
                                    "comptime value parameters currently require bool or integer types",
                                ));
                            }
                            function.parameters.push((name.clone(), ty.clone()));
                            env.value_types.insert(name.text.clone(), ty.clone());
                        }
                    }
                }
                function.generics.clear();
                function.name.text = format!("$abstract_{id}");
                abstracted.rewrite_function(*file, &mut function, &env)?;
                abstracted.project.sources[*file]
                    .unit
                    .functions
                    .push(function);
                Ok(())
            })();
            result.map_err(|e| self.project.sources[*file].diagnostic(e))?;
        }
        let program = crate::check::check_expanded(&abstracted.project, abstracted.types)?;
        self.bindings = program.dispatch_bindings;
        Ok(())
    }
}

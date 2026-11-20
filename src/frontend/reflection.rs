//! Typed schema evaluation in the declaration's visibility context.
use crate::aggregate::{Shape, Types};
use crate::check::Type;
use crate::diagnostics::Failure;
use crate::project::Project;
use crate::syntax::{
    self, Diagnostic, Expression, ExpressionKind as E, Generator, Result, Token, TypeExpr,
    TypeKind, Visibility,
};
use std::collections::{HashMap, HashSet};
mod functions;

#[derive(Clone)]
struct Schema {
    fields: Vec<(Token, TypeExpr, Visibility)>,
    resource: bool,
}

struct Reflection {
    project: Project,
    types: Types,
    schemas: Vec<(usize, Generator)>,
    records: Vec<(usize, Generator)>,
    evaluated: HashMap<usize, Schema>,
    generated: HashSet<usize>,
    active: HashSet<(bool, usize)>,
    resolving: HashSet<(usize, String)>,
    resolved: HashSet<(usize, String)>,
    steps: u64,
    root_steps: u64,
    start: std::time::Instant,
}

pub fn expand(project: &Project) -> std::result::Result<(Project, Types), Failure> {
    let _phase = crate::metrics::phase("reflection");
    let mut reflection = Reflection {
        project: project.clone(),
        types: Types::default(),
        schemas: Vec::new(),
        records: Vec::new(),
        evaluated: HashMap::new(),
        generated: HashSet::new(),
        active: HashSet::new(),
        resolving: HashSet::new(),
        resolved: HashSet::new(),
        steps: 0,
        root_steps: 0,
        start: std::time::Instant::now(),
    };
    let mut local = HashSet::new();
    let mut shared = HashSet::new();
    for (file, source) in project.sources.iter().enumerate() {
        for schema in &source.unit.schemas {
            if !local.insert((file, schema.name.text.clone()))
                || (schema.visibility != Visibility::Private
                    && !shared.insert((source.module.clone(), schema.name.text.clone())))
            {
                return Err(source.diagnostic(Diagnostic::new(
                    schema.name.offset,
                    "duplicate schema declaration",
                )));
            }
        }
        reflection
            .schemas
            .extend(source.unit.schemas.iter().cloned().map(|g| (file, g)));
        reflection.records.extend(
            source
                .unit
                .generated_records
                .iter()
                .cloned()
                .map(|g| (file, g)),
        );
    }
    for id in 0..reflection.schemas.len() {
        reflection.begin_root();
        let file = reflection.schemas[id].0;
        reflection
            .schema(id)
            .map_err(|e| project.sources[file].diagnostic(e))?;
    }
    for id in 0..reflection.records.len() {
        reflection.begin_root();
        let file = reflection.records[id].0;
        reflection
            .record(id)
            .map_err(|e| project.sources[file].diagnostic(e))?;
    }
    for (file, source) in project.sources.iter().enumerate() {
        for (id, function) in source.unit.functions.iter().enumerate() {
            if function.generator.is_some() {
                reflection.begin_root();
                let mut function = function.clone();
                reflection
                    .function(file, &mut function)
                    .map_err(|e| source.diagnostic(e))?;
                reflection.project.sources[file].unit.functions[id] = function;
            }
        }
    }
    crate::metrics::count("reflection_steps", reflection.steps);
    crate::metrics::count("schemas_evaluated", reflection.evaluated.len() as u64);
    Ok((reflection.project, reflection.types))
}

impl Reflection {
    fn begin_root(&mut self) {
        // Nested schema and type dependencies share this root's budget.
        self.root_steps = 0;
        self.start = std::time::Instant::now();
    }

    fn visible(
        &self,
        file: usize,
        owner: usize,
        declaration: &Generator,
        requested: &Token,
    ) -> bool {
        crate::project::visible(
            &self.project,
            file,
            owner,
            &declaration.name,
            declaration.visibility,
            &requested.text,
        )
    }
    fn enter(&mut self, schema: bool, id: usize, token: &Token) -> Result<()> {
        self.charge(1, token)?;
        if !self.active.insert((schema, id)) {
            return Err(Diagnostic::new(token.offset, "cyclic reflection generator"));
        }
        Ok(())
    }

    fn charge(&mut self, count: u64, token: &Token) -> Result<()> {
        if self.project.settings.cancelled() {
            return Err(Diagnostic::new(token.offset, "analysis cancelled"));
        }
        self.steps = self.steps.saturating_add(count);
        self.root_steps = self.root_steps.saturating_add(count);
        // Conservative cumulative allocation charge per generator, not total RSS.
        if self.root_steps > self.project.settings.steps
            || self.root_steps.saturating_mul(1024) > self.project.settings.memory
            || self.active.len() >= 128
            || self.start.elapsed().as_millis() >= u128::from(self.project.settings.milliseconds)
        {
            return Err(Diagnostic::new(
                token.offset,
                "reflection execution limit exceeded",
            ));
        }
        Ok(())
    }

    fn schema(&mut self, id: usize) -> Result<Schema> {
        if let Some(schema) = self.evaluated.get(&id) {
            let count = schema.fields.len();
            let token = self.schemas[id].1.name.clone();
            self.charge(count as u64, &token)?;
            return Ok(self.evaluated[&id].clone());
        }
        let (file, declaration) = self.schemas[id].clone();
        self.enter(true, id, &declaration.name)?;
        let schema = self.fields(file, &declaration.expression)?;
        self.active.remove(&(true, id));
        self.charge(schema.fields.len() as u64, &declaration.name)?;
        self.evaluated.insert(id, schema.clone());
        Ok(schema)
    }

    fn record(&mut self, id: usize) -> Result<()> {
        if self.generated.contains(&id) {
            return Ok(());
        }
        let (file, declaration) = self.records[id].clone();
        self.enter(false, id, &declaration.name)?;
        let E::Call(callee, args) = &declaration.expression.kind else {
            return Err(Diagnostic::new(
                declaration.name.offset,
                "record generator expects reflect.record(schema)",
            ));
        };
        if callee.token.text != "reflect.record" || args.len() != 1 {
            return Err(Diagnostic::new(
                callee.token.offset,
                "record generator expects reflect.record(schema)",
            ));
        }
        let schema = self.fields(file, &args[0])?;
        self.project.sources[file]
            .unit
            .records
            .push(syntax::Record {
                local: false,
                representation: None,
                derives: Vec::new(),
                name: declaration.name,
                lifetimes: Vec::new(),
                generics: Vec::new(),
                visibility: declaration.visibility,
                fields: schema.fields,
                tuple: false,
                resource: schema.resource,
            });
        self.active.remove(&(false, id));
        self.generated.insert(id);
        Ok(())
    }

    fn fields(&mut self, file: usize, expression: &Expression) -> Result<Schema> {
        self.charge(1, &expression.token)?;
        if matches!(expression.kind, E::Name) {
            let ids: Vec<_> = self
                .schemas
                .iter()
                .enumerate()
                .filter(|(_, (owner, declaration))| {
                    self.visible(file, *owner, declaration, &expression.token)
                })
                .map(|(id, _)| id)
                .collect();
            if ids.len() != 1 {
                return Err(Diagnostic::new(
                    expression.token.offset,
                    "schema needs one visible declaration",
                ));
            }
            return self.schema(ids[0]);
        }
        let E::Call(callee, args) = &expression.kind else {
            return Err(Diagnostic::new(
                expression.token.offset,
                "schema expects reflect.fields(Type)",
            ));
        };
        if callee.token.text == "reflect.select"
            && args.len() == 2
            && matches!(args[1].kind, E::Name)
        {
            let mut schema = self.fields(file, &args[0])?;
            schema
                .fields
                .retain(|(name, _, _)| name.text == args[1].token.text);
            if schema.fields.is_empty() {
                return Err(Diagnostic::new(
                    args[1].token.offset,
                    "unknown schema field",
                ));
            }
            return Ok(schema);
        }
        if callee.token.text != "reflect.fields"
            || args.len() != 1
            || !matches!(args[0].kind, E::Name)
        {
            return Err(Diagnostic::new(
                callee.token.offset,
                "schema expects reflect.fields(Type)",
            ));
        }
        let name = &args[0].token;
        self.dependencies(
            file,
            &TypeExpr {
                token: name.clone(),
                kind: TypeKind::Name,
            },
        )?;
        let ty = self.types.named(&self.project, file, name)?;
        let Type::Aggregate(key) = ty else {
            return Err(Diagnostic::new(
                name.offset,
                "field reflection requires a concrete record",
            ));
        };
        let Shape::Record {
            fields,
            tuple,
            resource,
            ..
        } = self.types.get(key).clone()
        else {
            return Err(Diagnostic::new(
                name.offset,
                "field reflection requires a concrete record",
            ));
        };
        if tuple {
            return Err(Diagnostic::new(
                name.offset,
                "field reflection requires a named record",
            ));
        }
        let mut reflected = Vec::new();
        self.charge(fields.len() as u64, name)?;
        for field in fields {
            let token = Token {
                text: field.name,
                ..name.clone()
            };
            self.types.field(&self.project, file, ty, &token)?;
            reflected.push((
                token.clone(),
                TypeExpr {
                    token,
                    kind: TypeKind::Resolved(field.ty),
                },
                Visibility::Public,
            ));
        }
        Ok(Schema {
            fields: reflected,
            resource,
        })
    }

    fn dependencies(&mut self, file: usize, ty: &TypeExpr) -> Result<()> {
        self.charge(1, &ty.token)?;
        match &ty.kind {
            TypeKind::Applied(elements) | TypeKind::Tuple(elements) => {
                for element in elements {
                    self.dependencies(file, element)?;
                }
            }
            TypeKind::Array(inner, _) | TypeKind::Reference { inner, .. } => {
                self.dependencies(file, inner)?;
            }
            TypeKind::Name => {
                if self.resolved.contains(&(file, ty.token.text.clone())) {
                    return Ok(());
                }
                if Type::parse(&ty.token, self.project.settings.pointer_bits).is_ok() {
                    return Ok(());
                }
                let ids: Vec<_> = self
                    .records
                    .iter()
                    .enumerate()
                    .filter(|(_, (owner, declaration))| {
                        self.visible(file, *owner, declaration, &ty.token)
                    })
                    .map(|(id, _)| id)
                    .collect();
                for id in ids {
                    self.record(id)?;
                }
                if !self.resolving.insert((file, ty.token.text.clone())) {
                    return Ok(());
                }
                if self.resolving.len() > 128 {
                    return Err(Diagnostic::new(
                        ty.token.offset,
                        "reflection type dependency depth limit exceeded",
                    ));
                }
                let mut fields = Vec::new();
                for (owner, source) in self.project.sources.iter().enumerate() {
                    for record in &source.unit.records {
                        if crate::project::visible(
                            &self.project,
                            file,
                            owner,
                            &record.name,
                            record.visibility,
                            &ty.token.text,
                        ) {
                            fields
                                .extend(record.fields.iter().map(|(_, ty, _)| (owner, ty.clone())));
                        }
                    }
                    for enumeration in &source.unit.enumerations {
                        if crate::project::visible(
                            &self.project,
                            file,
                            owner,
                            &enumeration.name,
                            enumeration.visibility,
                            &ty.token.text,
                        ) {
                            for (_, payload) in &enumeration.variants {
                                match payload {
                                    syntax::Payload::Unit => {}
                                    syntax::Payload::Tuple(types) => {
                                        fields.extend(types.iter().cloned().map(|ty| (owner, ty)));
                                    }
                                    syntax::Payload::Record(members) => fields.extend(
                                        members.iter().map(|(_, ty, _)| (owner, ty.clone())),
                                    ),
                                }
                            }
                        }
                    }
                }
                for (owner, field) in fields {
                    self.dependencies(owner, &field)?;
                }
                self.resolving.remove(&(file, ty.token.text.clone()));
                self.resolved.insert((file, ty.token.text.clone()));
            }
            TypeKind::Resolved(_) => {}
        }
        Ok(())
    }
}

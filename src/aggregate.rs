//! Nominal records and interned structural types shared by checking and C lowering.
use crate::check::Type;
use crate::project::Project;
use crate::syntax::{Diagnostic, Result, Token, TypeExpr, TypeKind, Visibility};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Key([u8; 32]);

impl Key {
    pub fn c_name(self) -> String {
        format!(
            "chalk_type_{}",
            self.0
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        )
    }
}

#[derive(Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    pub ty: Type,
    pub visibility: Visibility,
}

#[derive(Serialize, Deserialize)]
pub enum Shape {
    Record { file: usize, fields: Vec<Field> },
    Tuple(Vec<Type>),
    Array { element: Type, length: usize },
    Reference(Type),
}

#[derive(Serialize, Deserialize)]
pub struct Definition {
    pub key: Key,
    pub shape: Shape,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Types {
    pub definitions: Vec<Definition>,
    #[serde(skip)]
    resolving: Vec<Key>,
}

impl Types {
    pub fn get(&self, key: Key) -> &Shape {
        &self
            .definitions
            .iter()
            .find(|d| d.key == key)
            .expect("resolved type")
            .shape
    }

    fn insert(&mut self, identity: &[u8], shape: Shape) -> Type {
        let key = Key(Sha256::digest(identity).into());
        if !self.definitions.iter().any(|d| d.key == key) {
            self.definitions.push(Definition { key, shape });
        }
        Type::Aggregate(key)
    }

    pub fn tuple(&mut self, elements: Vec<Type>, token: &Token) -> Result<Type> {
        for &ty in &elements {
            self.value_type(ty, token)?;
        }
        let shape = Shape::Tuple(elements);
        Ok(self.insert(&serde_json::to_vec(&shape).unwrap(), shape))
    }

    pub fn array(&mut self, element: Type, length: usize, token: &Token) -> Result<Type> {
        self.value_type(element, token)?;
        let shape = Shape::Array { element, length };
        Ok(self.insert(&serde_json::to_vec(&shape).unwrap(), shape))
    }

    pub fn reference(&mut self, inner: Type, token: &Token) -> Result<Type> {
        self.value_type(inner, token)?;
        let shape = Shape::Reference(inner);
        Ok(self.insert(&serde_json::to_vec(&shape).unwrap(), shape))
    }

    pub fn is_reference(&self, ty: Type) -> bool {
        matches!(ty, Type::Aggregate(key) if matches!(self.get(key), Shape::Reference(_)))
    }

    pub fn value_type(&self, ty: Type, token: &Token) -> Result<()> {
        if ty == Type::Void || self.is_reference(ty) {
            return Err(Diagnostic::new(
                token.offset,
                "aggregate elements require sized values; storing references is not supported yet",
            )
            .end(token.end));
        }
        Ok(())
    }

    pub fn resolve(
        &mut self,
        project: &Project,
        file: usize,
        expression: &TypeExpr,
    ) -> Result<Type> {
        let token = &expression.token;
        match &expression.kind {
            TypeKind::Name => self.named(project, file, token),
            TypeKind::Tuple(elements) => {
                let types = elements
                    .iter()
                    .map(|e| self.resolve(project, file, e))
                    .collect::<Result<_>>()?;
                self.tuple(types, token)
            }
            TypeKind::Array(element, count) => {
                let element = self.resolve(project, file, element)?;
                self.array(element, length(count)?, token)
            }
            TypeKind::Reference(inner) => {
                let inner = self.resolve(project, file, inner)?;
                self.reference(inner, token)
            }
        }
    }

    pub fn named(&mut self, project: &Project, file: usize, token: &Token) -> Result<Type> {
        if let Ok(ty) = Type::parse(token) {
            return Ok(ty);
        }
        let source = &project.sources[file];
        let (module, name, imported) = if let Some((alias, name)) = token.text.split_once('.') {
            (source.imports.get(alias).map(String::as_str), name, true)
        } else {
            (Some(source.module.as_str()), token.text.as_str(), false)
        };
        let mut candidates = Vec::new();
        for (other_file, other) in project.sources.iter().enumerate() {
            if Some(other.module.as_str()) != module {
                continue;
            }
            for record in &other.unit.records {
                if record.name.text != name {
                    continue;
                }
                let visible = if imported {
                    record.visibility == Visibility::Public
                } else {
                    record.visibility != Visibility::Private || other_file == file
                };
                if visible {
                    candidates.push((other_file, record));
                }
            }
        }
        // File-private declarations shadow module declarations, as functions do.
        if candidates
            .iter()
            .any(|(_, r)| r.visibility == Visibility::Private)
        {
            candidates.retain(|(_, r)| r.visibility == Visibility::Private);
        }
        let [(record_file, record)] = candidates.as_slice() else {
            return Err(Diagnostic::new(
                token.offset,
                format!(
                    "unsupported type '{}': unknown, duplicate, or inaccessible declaration",
                    token.text
                ),
            )
            .end(token.end));
        };
        let owner = &project.sources[*record_file];
        let identity = if record.visibility == Visibility::Private {
            &owner.logical
        } else {
            &owner.module
        };
        let key = Key(Sha256::digest(format!("record\0{identity}\0{name}").as_bytes()).into());
        if self.resolving.contains(&key) {
            return Err(
                Diagnostic::new(token.offset, "recursive value type has no finite layout")
                    .end(token.end),
            );
        }
        if !self.definitions.iter().any(|d| d.key == key) {
            self.resolving.push(key);
            let result = (|| {
                let mut fields: Vec<Field> = Vec::new();
                for (name, expression, visibility) in &record.fields {
                    if fields.iter().any(|f| f.name == name.text) {
                        return Err(
                            Diagnostic::new(name.offset, "duplicate record field").end(name.end)
                        );
                    }
                    let ty = self.resolve(project, *record_file, expression)?;
                    self.value_type(ty, &expression.token)?;
                    fields.push(Field {
                        name: name.text.clone(),
                        ty,
                        visibility: *visibility,
                    });
                }
                Ok(Shape::Record {
                    file: *record_file,
                    fields,
                })
            })();
            self.resolving.pop();
            self.definitions.push(Definition {
                key,
                shape: result?,
            });
        }
        Ok(Type::Aggregate(key))
    }

    pub fn field(
        &self,
        project: &Project,
        file: usize,
        ty: Type,
        token: &Token,
    ) -> Result<(usize, Type)> {
        let Type::Aggregate(key) = ty else {
            return Err(Diagnostic::new(
                token.offset,
                "field access requires a record or tuple",
            ));
        };
        match self.get(key) {
            Shape::Record {
                file: owner,
                fields,
            } => {
                let (index, field) = fields
                    .iter()
                    .enumerate()
                    .find(|(_, f)| f.name == token.text)
                    .ok_or_else(|| {
                        Diagnostic::new(token.offset, format!("unknown field '{}'", token.text))
                    })?;
                if (*owner != file && field.visibility == Visibility::Private)
                    || (project.sources[*owner].module != project.sources[file].module
                        && field.visibility != Visibility::Public)
                {
                    return Err(Diagnostic::new(
                        token.offset,
                        "field is not visible in this scope",
                    ));
                }
                Ok((index, field.ty))
            }
            Shape::Tuple(elements) => {
                let index = token
                    .text
                    .parse::<usize>()
                    .ok()
                    .filter(|&i| i < elements.len())
                    .ok_or_else(|| {
                        Diagnostic::new(token.offset, "tuple field index is out of bounds")
                    })?;
                Ok((index, elements[index]))
            }
            _ => Err(Diagnostic::new(
                token.offset,
                "field access requires a record or tuple",
            )),
        }
    }

    pub fn children(&self, ty: Type) -> (usize, Option<Type>) {
        match ty {
            Type::Aggregate(key) => match self.get(key) {
                Shape::Record { fields, .. } => (fields.len(), None),
                Shape::Tuple(elements) => (elements.len(), None),
                Shape::Array { element, length } => (*length, Some(*element)),
                Shape::Reference(_) => (0, None),
            },
            _ => (0, None),
        }
    }

    pub fn child(&self, ty: Type, index: usize) -> Type {
        let Type::Aggregate(key) = ty else {
            unreachable!()
        };
        match self.get(key) {
            Shape::Record { fields, .. } => fields[index].ty,
            Shape::Tuple(elements) => elements[index],
            Shape::Array { element, .. } => *element,
            Shape::Reference(_) => unreachable!(),
        }
    }
}

pub fn length(token: &Token) -> Result<usize> {
    let integer = crate::arithmetic::integer::Integer {
        signed: false,
        bits: usize::BITS as u8,
        index: true,
    };
    crate::check::integer(&token.text, token.offset, integer)?
        .parse()
        .map_err(|_| {
            Diagnostic::new(
                token.offset,
                "array length must be a nonnegative integer literal",
            )
        })
}

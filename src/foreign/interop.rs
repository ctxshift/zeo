//! The deliberately restricted, explicitly reviewed C ABI boundary.
use crate::aggregate::{Shape, Types};
use crate::check::Type;
use crate::syntax::{self, Diagnostic, Result, Token};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy)]
pub(crate) enum PointerSizedInteger {
    Signed,
    Unsigned,
}

pub(crate) fn pointer_sized_typedef(
    ty: clang::Type<'_>,
    origin: Option<clang::Entity<'_>>,
) -> Option<PointerSizedInteger> {
    use clang::TypeKind;
    let name = ty.get_typedef_name()?;
    if !matches!(name.as_str(), "size_t" | "ptrdiff_t") {
        return None;
    }
    let declaration = ty
        .get_elaborated_type()
        .unwrap_or(ty)
        .get_declaration()
        .or_else(|| lookup_using_type(ty, origin?, &name))?;
    let declaration = follow_using_declarations(declaration, &name)?;
    if declaration.get_name().as_deref() != Some(name.as_str())
        || !standard_typedef_scope(declaration)
    {
        return None;
    }
    let canonical = ty.get_canonical_type();
    let integer = match (name.as_str(), canonical.get_kind()) {
        (
            "ptrdiff_t",
            TypeKind::SChar | TypeKind::Short | TypeKind::Int | TypeKind::Long | TypeKind::LongLong,
        ) => PointerSizedInteger::Signed,
        (
            "size_t",
            TypeKind::UChar
            | TypeKind::UShort
            | TypeKind::UInt
            | TypeKind::ULong
            | TypeKind::ULongLong,
        ) => PointerSizedInteger::Unsigned,
        _ => return None,
    };
    // Canonical integer kinds identify the fundamental type independently
    // of top-level const or volatile qualifiers on the use site.
    let underlying = declaration
        .get_typedef_underlying_type()?
        .get_canonical_type();
    if underlying.get_kind() != canonical.get_kind() {
        return None;
    }
    let pointer_bytes = declaration
        .get_translation_unit()
        .get_target()
        .pointer_width
        / 8;
    (canonical.get_sizeof().ok()? == pointer_bytes).then_some(integer)
}

fn standard_typedef_scope(declaration: clang::Entity<'_>) -> bool {
    use clang::EntityKind;
    if !matches!(
        declaration.get_kind(),
        EntityKind::TypedefDecl | EntityKind::TypeAliasDecl
    ) {
        return false;
    }
    let Some(mut scope) = semantic_scope(declaration) else {
        return false;
    };
    if scope == scope.get_translation_unit().get_entity() {
        return true;
    }
    while scope.get_kind() == EntityKind::Namespace
        && scope.is_inline_namespace()
        && !scope.is_anonymous()
    {
        let Some(parent) = scope.get_semantic_parent() else {
            return false;
        };
        scope = parent;
    }
    is_std_namespace(scope)
}

fn semantic_scope(mut entity: clang::Entity<'_>) -> Option<clang::Entity<'_>> {
    loop {
        entity = entity.get_semantic_parent()?;
        if entity.get_kind() != clang::EntityKind::LinkageSpec {
            return Some(entity);
        }
    }
}

fn is_std_namespace(entity: clang::Entity<'_>) -> bool {
    entity.get_kind() == clang::EntityKind::Namespace
        && entity.get_name().as_deref() == Some("std")
        && semantic_scope(entity)
            .is_some_and(|parent| parent == entity.get_translation_unit().get_entity())
}

fn lookup_using_type<'tu>(
    ty: clang::Type<'tu>,
    origin: clang::Entity<'tu>,
    name: &str,
) -> Option<clang::Entity<'tu>> {
    use clang::EntityKind;
    // For Clang using-types, the type name is available even when the
    // declaration cursor is missing. Recover the lookup scope from the use.
    let spelling = ty.get_display_name();
    let qualified = spelling
        .split_whitespace()
        .find(|word| !matches!(*word, "const" | "volatile"))?;
    if qualified == name
        && let Some(declaration) = origin
            .get_children()
            .into_iter()
            .filter(|child| child.get_kind() == EntityKind::TypeRef)
            .filter_map(|child| child.get_reference())
            .find(|declaration| declaration.get_name().as_deref() == Some(name))
    {
        return Some(declaration);
    }
    let mut order = AstOrder::default();
    let origin_path = order.path(origin)?;
    let mut lookup = UsingLookup {
        origin_path,
        order,
        name,
    };
    if let Some((qualification, selected)) = qualified.rsplit_once("::") {
        if selected != name {
            return None;
        }
        let scope = if qualification.is_empty() {
            origin.get_translation_unit().get_entity()
        } else {
            let qualifier = qualification.rsplit("::").next()?;
            origin
                .get_children()
                .into_iter()
                .rfind(|child| {
                    child.get_kind() == EntityKind::NamespaceRef
                        && child.get_name().as_deref() == Some(qualifier)
                })?
                .get_reference()
                .and_then(namespace_target)?
        };
        let candidates = lookup.qualified_candidates(scope, &mut HashSet::new());
        return lookup.resolve(candidates);
    }
    if qualified != name {
        return None;
    }
    lookup.unqualified(origin)
}

fn namespace_target(mut entity: clang::Entity<'_>) -> Option<clang::Entity<'_>> {
    use clang::EntityKind;
    while entity.get_kind() == EntityKind::NamespaceAlias {
        entity = entity
            .get_children()
            .into_iter()
            .rfind(|child| child.get_kind() == EntityKind::NamespaceRef)?
            .get_reference()?;
    }
    (entity.get_kind() == EntityKind::Namespace).then_some(entity)
}

#[derive(Default)]
struct AstOrder<'tu> {
    positions: HashMap<clang::Entity<'tu>, (clang::Entity<'tu>, usize)>,
}

impl<'tu> AstOrder<'tu> {
    fn children(&mut self, parent: clang::Entity<'tu>) -> Vec<clang::Entity<'tu>> {
        let children = parent.get_children();
        for (index, &child) in children.iter().enumerate() {
            self.positions.entry(child).or_insert((parent, index));
        }
        children
    }

    fn path(&mut self, mut entity: clang::Entity<'tu>) -> Option<Vec<usize>> {
        let root = entity.get_translation_unit().get_entity();
        let mut path = Vec::new();
        while entity != root {
            if !self.positions.contains_key(&entity) {
                self.children(entity.get_lexical_parent()?);
            }
            let &(parent, index) = self.positions.get(&entity)?;
            path.push(index);
            entity = parent;
        }
        path.reverse();
        Some(path)
    }
}

struct UsingLookup<'tu, 'name> {
    origin_path: Vec<usize>,
    order: AstOrder<'tu>,
    name: &'name str,
}

impl<'tu> UsingLookup<'tu, '_> {
    fn unqualified(&mut self, origin: clang::Entity<'tu>) -> Option<clang::Entity<'tu>> {
        let mut attached = HashMap::<_, Vec<_>>::new();
        for scope in enclosing_scopes(origin) {
            let members = self.transparent_members(scope);
            let mut pending: Vec<_> = directive_targets(&members).collect();
            let mut visited = HashSet::new();
            while let Some(nominated) = pending.pop() {
                let nominated = nominated.get_canonical_entity();
                if !visited.insert(nominated) {
                    continue;
                }
                // A transitive directive acts as if written in the scope of
                // the original directive, even when its target is farther away.
                if let Some(common) = common_enclosing_scope(scope, nominated) {
                    attached.entry(common).or_default().push(nominated);
                }
                pending.extend(directive_targets(&self.transparent_members(nominated)));
            }

            let mut candidates = self.direct_candidates(&members, &mut HashSet::new());
            if let Some(nominated) = attached.remove(&scope.get_canonical_entity()) {
                for namespace in nominated {
                    let members = self.transparent_members(namespace);
                    candidates.extend(self.direct_candidates(&members, &mut HashSet::new()));
                }
            }
            if !candidates.is_empty() {
                return self.resolve(candidates);
            }
        }
        None
    }

    fn qualified_candidates(
        &mut self,
        scope: clang::Entity<'tu>,
        visited: &mut HashSet<clang::Entity<'tu>>,
    ) -> Vec<clang::Entity<'tu>> {
        if !visited.insert(scope.get_canonical_entity()) {
            return Vec::new();
        }
        let members = self.transparent_members(scope);
        let candidates = self.direct_candidates(&members, &mut HashSet::new());
        if !candidates.is_empty() {
            return candidates;
        }
        directive_targets(&members)
            .flat_map(|namespace| self.qualified_candidates(namespace, visited))
            .collect()
    }

    fn direct_candidates(
        &mut self,
        members: &[clang::Entity<'tu>],
        bases: &mut HashSet<clang::Entity<'tu>>,
    ) -> Vec<clang::Entity<'tu>> {
        use clang::EntityKind;
        let candidates: Vec<_> = members
            .iter()
            .copied()
            .filter(|entity| {
                matches!(
                    entity.get_kind(),
                    EntityKind::TypedefDecl
                        | EntityKind::TypeAliasDecl
                        | EntityKind::UsingDeclaration
                ) && entity.get_name().as_deref() == Some(self.name)
            })
            .collect();
        if !candidates.is_empty() {
            return candidates;
        }
        let mut inherited = Vec::new();
        for base in members
            .iter()
            .filter(|entity| entity.get_kind() == EntityKind::BaseSpecifier)
            .filter_map(|entity| {
                entity
                    .get_type()?
                    .get_canonical_type()
                    .get_declaration()?
                    .get_definition()
            })
        {
            if bases.insert(base.get_canonical_entity()) {
                let members = self.transparent_members(base);
                inherited.extend(self.direct_candidates(&members, bases));
            }
        }
        inherited
    }

    fn transparent_members(&mut self, scope: clang::Entity<'tu>) -> Vec<clang::Entity<'tu>> {
        use clang::EntityKind;
        let mut members = Vec::new();
        let mut pending = vec![scope];
        let mut visited = HashSet::new();
        while let Some(scope) = pending.pop() {
            if !visited.insert(scope.get_canonical_entity()) {
                continue;
            }
            for member in scope_members(scope, &mut self.order) {
                let relevant = match member.get_kind() {
                    EntityKind::Namespace => member.is_inline_namespace() || member.is_anonymous(),
                    EntityKind::BaseSpecifier | EntityKind::UsingDirective => true,
                    EntityKind::TypedefDecl
                    | EntityKind::TypeAliasDecl
                    | EntityKind::UsingDeclaration => {
                        member.get_name().as_deref() == Some(self.name)
                    }
                    _ => false,
                };
                // Lexical AST order compares declarations across includes
                // and reopened namespaces as well as within a file.
                if !relevant
                    || self
                        .order
                        .path(member)
                        .is_none_or(|path| path > self.origin_path)
                {
                    continue;
                }
                if member.get_kind() == EntityKind::Namespace && member.is_inline_namespace() {
                    pending.push(member);
                } else {
                    members.push(member);
                }
            }
        }
        members
    }

    fn resolve(&self, candidates: Vec<clang::Entity<'tu>>) -> Option<clang::Entity<'tu>> {
        let mut declarations = candidates.into_iter().map(|candidate| {
            follow_using_declarations(candidate, self.name)
                .map(|entity| entity.get_canonical_entity())
        });
        let first = declarations.next()??;
        declarations
            .all(|declaration| declaration == Some(first))
            .then_some(first)
    }
}

fn enclosing_scopes(entity: clang::Entity<'_>) -> impl Iterator<Item = clang::Entity<'_>> {
    std::iter::successors(semantic_scope(entity), |scope| semantic_scope(*scope))
}

fn common_enclosing_scope<'tu>(
    source: clang::Entity<'tu>,
    target: clang::Entity<'tu>,
) -> Option<clang::Entity<'tu>> {
    let target_scopes: HashSet<_> = std::iter::once(target)
        .chain(enclosing_scopes(target))
        .map(|scope| scope.get_canonical_entity())
        .collect();
    std::iter::once(source)
        .chain(enclosing_scopes(source))
        .map(|scope| scope.get_canonical_entity())
        .find(|scope| target_scopes.contains(scope))
}

fn directive_targets<'a, 'tu>(
    members: &'a [clang::Entity<'tu>],
) -> impl Iterator<Item = clang::Entity<'tu>> + 'a {
    use clang::EntityKind;
    members
        .iter()
        .copied()
        .filter_map(|member| match member.get_kind() {
            EntityKind::Namespace if member.is_anonymous() => Some(member),
            EntityKind::UsingDirective => member
                .get_children()
                .into_iter()
                .rfind(|child| child.get_kind() == EntityKind::NamespaceRef)?
                .get_reference()
                .and_then(namespace_target),
            _ => None,
        })
}

fn scope_members<'tu>(
    scope: clang::Entity<'tu>,
    order: &mut AstOrder<'tu>,
) -> Vec<clang::Entity<'tu>> {
    use clang::EntityKind;
    if scope.get_kind() != EntityKind::Namespace {
        return declarations(scope, order);
    }
    // A namespace can be reopened. Its canonical cursor identifies every
    // declaration of that scope, including declarations inside linkage blocks.
    let canonical = scope.get_canonical_entity();
    let Some(parent) = semantic_scope(scope) else {
        return Vec::new();
    };
    scope_members(parent, order)
        .into_iter()
        .filter(|entity| {
            entity.get_kind() == EntityKind::Namespace && entity.get_canonical_entity() == canonical
        })
        .flat_map(|entity| declarations(entity, order))
        .collect()
}

fn declarations<'tu>(
    scope: clang::Entity<'tu>,
    order: &mut AstOrder<'tu>,
) -> Vec<clang::Entity<'tu>> {
    use clang::EntityKind;
    let mut members = Vec::new();
    for child in order.children(scope) {
        if child.get_kind() == EntityKind::LinkageSpec {
            members.extend(declarations(child, order));
        } else {
            members.push(child);
        }
    }
    members
}

fn follow_using_declarations<'tu>(
    mut declaration: clang::Entity<'tu>,
    name: &str,
) -> Option<clang::Entity<'tu>> {
    use clang::EntityKind;
    let mut visited = HashSet::new();
    while declaration.get_kind() == EntityKind::UsingDeclaration {
        if !visited.insert(declaration) {
            return None;
        }
        let reference = declaration.get_reference()?;
        declaration = if reference.get_kind() == EntityKind::OverloadedDeclRef {
            reference
                .get_overloaded_declarations()?
                .into_iter()
                .find(|entity| {
                    matches!(
                        entity.get_kind(),
                        EntityKind::TypedefDecl
                            | EntityKind::TypeAliasDecl
                            | EntityKind::UsingDeclaration
                    ) && entity.get_name().as_deref() == Some(name)
                })?
        } else {
            reference
        };
    }
    Some(declaration)
}

impl Types {
    pub fn representation(&self, ty: Type) -> Option<syntax::Representation> {
        let Type::Aggregate(key) = ty else {
            return None;
        };
        self.definitions
            .iter()
            .find(|d| d.key == key)?
            .representation
    }

    pub fn c_scalar(ty: Type) -> bool {
        matches!(ty, Type::Bool | Type::Float(_))
            || matches!(ty, Type::Integer(i) if i.index || matches!(i.bits, 8 | 16 | 32 | 64))
    }

    fn peel_transparent(&self, mut ty: Type) -> Type {
        while self.is_transparent(ty) {
            let Type::Aggregate(key) = ty else {
                break;
            };
            let Shape::Record {
                fields,
                resource: false,
                ..
            } = self.get(key)
            else {
                break;
            };
            let [field] = fields.as_slice() else {
                break;
            };
            ty = field.ty;
        }
        ty
    }

    pub fn c_value(&self, ty: Type) -> bool {
        if Self::c_scalar(ty) {
            return true;
        }
        let Type::Aggregate(key) = ty else {
            return false;
        };
        match self.get(key) {
            Shape::Memory(crate::memory::Kind::RawPointer)
            | Shape::RawPtr(_)
            | Shape::Callback { .. } => true,
            Shape::Record {
                fields,
                tuple,
                resource: false,
                ..
            } => {
                if self.is_transparent(ty) {
                    fields.len() == 1 && self.c_value(fields[0].ty)
                } else {
                    self.representation(ty).is_some()
                        && !fields.is_empty()
                        && fields
                            .iter()
                            .all(|f| (*tuple || c_identifier(&f.name)) && self.c_field(f.ty))
                }
            }
            _ => false,
        }
    }

    fn c_field(&self, ty: Type) -> bool {
        if let Type::Aggregate(key) = ty
            && let Shape::Array { element, length } = self.get(key)
        {
            return *length != 0 && self.c_field(*element);
        }
        self.c_value(ty)
    }

    pub fn callback(&mut self, parameters: Vec<Type>, result: Type, token: &Token) -> Result<Type> {
        let compatible = |ty| {
            let peeled = self.peel_transparent(ty);
            Self::c_scalar(peeled)
                || matches!(peeled, Type::Aggregate(key) if matches!(self.get(key), Shape::Memory(crate::memory::Kind::RawPointer)))
        };
        if parameters.iter().any(|ty| !compatible(*ty))
            || !(result == Type::Void || compatible(result))
        {
            return Err(Diagnostic::new(
                token.offset,
                "C callbacks require scalar or RawPointer parameters and a scalar, RawPointer, or void result",
            ));
        }
        let shape = Shape::Callback { parameters, result };
        Ok(self.intern_callback(shape))
    }
}

pub fn validate(
    project: &crate::project::Project,
    types: &Types,
    declarations: &[(usize, &syntax::Function)],
    signatures: &[(Vec<Type>, Type)],
) -> std::result::Result<(), crate::diagnostics::Failure> {
    let mut symbols = BTreeMap::new();
    for ((file, function), (parameters, result)) in declarations.iter().zip(signatures) {
        if function.boundary.is_none() {
            continue;
        }
        if project.sources[*file].wit_generated {
            continue;
        }
        if project.settings.platform.requires_package_c_backend()
            && !project.sources[*file]
                .c_backends
                .available(project.settings.platform)
            && !(function.boundary == Some(syntax::Boundary::Export)
                && project
                    .sources
                    .iter()
                    .any(|source| source.c_backends.available(project.settings.platform)))
        {
            return Err(project.sources[*file].diagnostic(
                Diagnostic::new(
                    function.name.offset,
                    "C declarations on this target require package-local common-sources or wasi-sources; use WIT for component imports and exports",
                )
                .code("E0302"),
            ));
        }
        let symbol = function.link_name.as_deref().unwrap_or(&function.name.text);
        let cpp_adapter = project.sources[*file].cpp_generated
            && function.boundary == Some(syntax::Boundary::Import);
        let invalid = if function.asynchronous {
            Some("C boundaries cannot be async")
        } else if symbol == "main" || symbol.starts_with("zeo_") || !c_identifier(symbol) {
            Some("C boundary symbol is reserved")
        } else if symbols
            .insert(symbol, cpp_adapter)
            .is_some_and(|previous| !(previous && cpp_adapter))
        {
            Some("duplicate C boundary symbol across modules")
        } else if function.visibility == syntax::Visibility::Private {
            Some("C boundary declarations cannot be file-private")
        } else if parameters.iter().any(|ty| !types.c_value(*ty))
            || !(*result == Type::Void || types.c_value(*result))
        {
            Some(
                "C boundaries require ABI scalars, RawPointer, Callback, or nonempty repr(C) value records",
            )
        } else {
            None
        };
        if let Some(message) = invalid {
            return Err(
                project.sources[*file].diagnostic(Diagnostic::new(function.name.offset, message))
            );
        }
    }
    for definition in &types.definitions {
        if let Some(repr) = definition.representation {
            let Shape::Record { file, fields, .. } = &definition.shape else {
                unreachable!()
            };
            if repr.transparent {
                if fields.len() != 1 {
                    return Err(project.sources[*file].diagnostic(Diagnostic::new(
                        0,
                        "repr(transparent) requires a struct with exactly one field",
                    )));
                }
            } else if !types.c_value(Type::Aggregate(definition.key)) {
                return Err(project.sources[*file].diagnostic(Diagnostic::new(
                    0,
                    "repr(C) records require nonempty C-compatible fields without resource ownership",
                )));
            }
        }
    }
    Ok(())
}

fn c_identifier(name: &str) -> bool {
    !name.starts_with('_')
        && !matches!(
            name,
            "auto"
                | "break"
                | "case"
                | "char"
                | "const"
                | "continue"
                | "default"
                | "do"
                | "double"
                | "else"
                | "enum"
                | "extern"
                | "float"
                | "for"
                | "goto"
                | "if"
                | "inline"
                | "int"
                | "long"
                | "register"
                | "restrict"
                | "return"
                | "short"
                | "signed"
                | "sizeof"
                | "static"
                | "struct"
                | "switch"
                | "typedef"
                | "union"
                | "unsigned"
                | "void"
                | "volatile"
                | "while"
                | "bool"
                | "true"
                | "false"
        )
}

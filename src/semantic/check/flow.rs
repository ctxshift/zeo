//! Flow-sensitive initialization and responsibility for recoverable errors.
use crate::aggregate::Types;
use crate::check::Type;
use std::collections::{BTreeMap, BTreeSet};

/// Sparse subtree overrides avoid expanding large arrays to track their results.
#[derive(Clone, Default)]
struct FieldMask {
    whole: bool,
    fields: BTreeMap<usize, FieldMask>,
}

impl FieldMask {
    fn uniform(whole: bool) -> Self {
        Self {
            whole,
            fields: BTreeMap::new(),
        }
    }

    fn set(&mut self, path: &[usize], value: bool) {
        if let Some((first, rest)) = path.split_first() {
            self.fields
                .entry(*first)
                .or_insert_with(|| Self::uniform(self.whole))
                .set(rest, value);
        } else {
            *self = Self::uniform(value);
        }
    }

    fn has(
        &self,
        path: &[usize],
        ty: Type,
        types: &Types,
        relevant: fn(&Types, Type) -> bool,
        intrinsic_resource: bool,
    ) -> bool {
        if let Some((first, rest)) = path.split_first() {
            return self
                .fields
                .get(first)
                .unwrap_or(&Self::uniform(self.whole))
                .has(
                    rest,
                    types.child(ty, *first),
                    types,
                    relevant,
                    intrinsic_resource,
                );
        }
        if self.fields.is_empty() {
            return self.whole && relevant(types, ty);
        }
        if intrinsic_resource
            && self.whole
            && types.is_resource(ty)
            && !types.has_resource_fields(ty)
        {
            return true;
        }
        let (count, element) = types.children(ty);
        if let Some(element) = element {
            (self.whole && self.fields.len() < count && relevant(types, element))
                || self
                    .fields
                    .values()
                    .any(|v| v.has(&[], element, types, relevant, intrinsic_resource))
        } else {
            (0..count).any(|i| {
                self.fields
                    .get(&i)
                    .unwrap_or(&Self::uniform(self.whole))
                    .has(&[], types.child(ty, i), types, relevant, intrinsic_resource)
            })
        }
    }

    fn combine(&self, other: &Self, operation: fn(bool, bool) -> bool) -> Self {
        let whole = operation(self.whole, other.whole);
        let fields = self
            .fields
            .keys()
            .chain(other.fields.keys())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|i| {
                (
                    *i,
                    self.fields
                        .get(i)
                        .unwrap_or(&Self::uniform(self.whole))
                        .combine(
                            other.fields.get(i).unwrap_or(&Self::uniform(other.whole)),
                            operation,
                        ),
                )
            })
            .collect();
        Self { whole, fields }
    }
}

#[derive(Clone, Default)]
enum Init {
    Full,
    #[default]
    Empty,
    Fields(BTreeMap<usize, Init>),
}

impl Init {
    fn contains(&self, path: &[usize]) -> bool {
        match self {
            Self::Full => true,
            Self::Fields(fields) => path.split_first().is_some_and(|(first, rest)| {
                fields.get(first).is_some_and(|value| value.contains(rest))
            }),
            Self::Empty => false,
        }
    }

    fn overlaps(&self, path: &[usize]) -> bool {
        match self {
            Self::Full => true,
            Self::Empty => false,
            Self::Fields(fields) => path.split_first().is_none_or(|(first, rest)| {
                fields.get(first).is_some_and(|value| value.overlaps(rest))
            }),
        }
    }

    fn initialize(&mut self, path: &[usize], ty: Type, types: &Types) {
        let Some((first, rest)) = path.split_first() else {
            *self = Self::Full;
            return;
        };
        if matches!(self, Self::Full) {
            return;
        }
        if matches!(self, Self::Empty) {
            *self = Self::Fields(BTreeMap::new());
        }
        let Self::Fields(fields) = self else {
            unreachable!()
        };
        fields
            .entry(*first)
            .or_default()
            .initialize(rest, types.child(ty, *first), types);
        if fields.len() == types.children(ty).0 && fields.values().all(|i| matches!(i, Self::Full))
        {
            *self = Self::Full;
        }
    }

    fn merge(&self, other: &Self, union: bool) -> Self {
        match (self, other) {
            (Self::Full, _) | (_, Self::Full) if union => Self::Full,
            (Self::Empty, _) | (_, Self::Empty) if !union => Self::Empty,
            (Self::Full | Self::Empty, value) | (value, Self::Full | Self::Empty) => value.clone(),
            (Self::Fields(left), Self::Fields(right)) => {
                let mut fields = BTreeMap::new();
                for key in left.keys().chain(right.keys()).collect::<BTreeSet<_>>() {
                    let value = left
                        .get(key)
                        .unwrap_or(&Self::Empty)
                        .merge(right.get(key).unwrap_or(&Self::Empty), union);
                    if !matches!(value, Self::Empty) {
                        fields.insert(*key, value);
                    }
                }
                Self::Fields(fields)
            }
        }
    }
}

#[derive(Clone, Default)]
pub struct State {
    definite: BTreeMap<usize, Init>,
    possible: BTreeMap<usize, Init>,
    pending_results: BTreeMap<usize, FieldMask>,
    owners: BTreeMap<usize, FieldMask>,
    moved: BTreeMap<usize, FieldMask>,
    wholly_moved: BTreeSet<usize>,
}

impl State {
    pub fn contains(&self, root: usize, path: &[usize]) -> bool {
        self.definite
            .get(&root)
            .is_some_and(|value| value.contains(path))
    }
    pub fn overlaps(&self, root: usize, path: &[usize]) -> bool {
        self.possible
            .get(&root)
            .is_some_and(|value| value.overlaps(path))
    }
    pub fn initialize(&mut self, root: usize, path: &[usize], ty: Type, types: &Types) {
        self.store_result(root, path, ty, types);
        self.wholly_moved.remove(&root);
        if let Some(moved) = self.moved.get_mut(&root) {
            moved.set(path, false);
        }
        self.definite
            .entry(root)
            .or_default()
            .initialize(path, ty, types);
        self.possible
            .entry(root)
            .or_default()
            .initialize(path, ty, types);
        let mut target = ty;
        for field in path {
            target = types.child(target, *field);
        }
        if types.owns_resources(target) {
            self.owners.entry(root).or_default().set(path, true);
        }
        // A designated resource acquires its intrinsic obligation when its
        // representation becomes complete. Plain-field writes must preserve it.
        let mut ancestor = ty;
        for depth in 0..=path.len() {
            let prefix = &path[..depth];
            if types.is_resource(ancestor)
                && self.contains(root, prefix)
                && !self.is_moved(root, prefix, ty, types)
            {
                self.owners.entry(root).or_default().set(prefix, true);
            }
            if let Some(field) = path.get(depth) {
                ancestor = types.child(ancestor, *field);
            }
        }
    }
    pub fn merge(&self, other: &Self) -> Self {
        let combine = |left: &BTreeMap<usize, Init>, right: &BTreeMap<usize, Init>, union| {
            left.keys()
                .chain(right.keys())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(|key| {
                    (
                        *key,
                        left.get(key)
                            .unwrap_or(&Init::Empty)
                            .merge(right.get(key).unwrap_or(&Init::Empty), union),
                    )
                })
                .collect()
        };
        Self {
            definite: combine(&self.definite, &other.definite, false),
            possible: combine(&self.possible, &other.possible, true),
            owners: merge_pending(&self.owners, &other.owners),
            moved: merge_pending(&self.moved, &other.moved),
            wholly_moved: self
                .wholly_moved
                .intersection(&other.wholly_moved)
                .copied()
                .collect(),
            pending_results: merge_pending(&self.pending_results, &other.pending_results),
        }
    }

    pub fn handle_result(&mut self, root: usize, path: &[usize]) {
        if let Some(pending) = self.pending_results.get_mut(&root) {
            pending.set(path, false);
        }
    }

    pub fn store_result(&mut self, root: usize, path: &[usize], ty: Type, types: &Types) {
        if types.contains_result(ty) {
            self.pending_results
                .entry(root)
                .or_default()
                .set(path, true);
        }
    }

    pub fn has_result(&self, root: usize, path: &[usize], ty: Type, types: &Types) -> bool {
        self.pending_results
            .get(&root)
            .is_some_and(|p| p.has(path, ty, types, Types::contains_result, false))
    }

    pub fn has_new_result(&self, before: &Self, root: usize, ty: Type, types: &Types) -> bool {
        self.pending_results.get(&root).is_some_and(|pending| {
            pending
                .combine(
                    before
                        .pending_results
                        .get(&root)
                        .unwrap_or(&FieldMask::default()),
                    |a, b| a && !b,
                )
                .has(&[], ty, types, Types::contains_result, false)
        })
    }

    pub fn has_owner(&self, root: usize, path: &[usize], ty: Type, types: &Types) -> bool {
        self.owners
            .get(&root)
            .is_some_and(|p| p.has(path, ty, types, Types::owns_resources, true))
    }

    pub fn is_moved(&self, root: usize, path: &[usize], ty: Type, types: &Types) -> bool {
        self.moved
            .get(&root)
            .is_some_and(|p| p.has(path, ty, types, |_, _| true, false))
    }

    pub fn move_out(&mut self, root: usize, path: &[usize]) {
        if path.is_empty() {
            self.wholly_moved.insert(root);
        }
        self.moved.entry(root).or_default().set(path, true);
        if let Some(owner) = self.owners.get_mut(&root) {
            owner.set(path, false);
        }
        self.handle_result(root, path);
    }

    pub fn is_wholly_moved(&self, root: usize) -> bool {
        self.wholly_moved.contains(&root)
    }

    pub fn has_new_owner(&self, before: &Self, root: usize, ty: Type, types: &Types) -> bool {
        self.owners.get(&root).is_some_and(|pending| {
            pending
                .combine(
                    before.owners.get(&root).unwrap_or(&FieldMask::default()),
                    |a, b| a && !b,
                )
                .has(&[], ty, types, Types::owns_resources, true)
        })
    }

    pub fn has_new_move(&self, before: &Self, root: usize, ty: Type, types: &Types) -> bool {
        self.moved.get(&root).is_some_and(|moved| {
            moved
                .combine(
                    before.moved.get(&root).unwrap_or(&FieldMask::default()),
                    |a, b| a && !b,
                )
                .has(&[], ty, types, |_, _| true, false)
        })
    }
}

fn merge_pending(
    left: &BTreeMap<usize, FieldMask>,
    right: &BTreeMap<usize, FieldMask>,
) -> BTreeMap<usize, FieldMask> {
    left.keys()
        .chain(right.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|id| {
            (
                *id,
                left.get(id)
                    .unwrap_or(&FieldMask::default())
                    .combine(right.get(id).unwrap_or(&FieldMask::default()), |a, b| {
                        a || b
                    }),
            )
        })
        .collect()
}

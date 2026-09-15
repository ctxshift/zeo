//! Flow-sensitive initialization, compressed at each completely initialized value.
use crate::aggregate::Types;
use crate::check::Type;
use std::collections::BTreeMap;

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
            (Self::Full, value) | (value, Self::Full) => value.clone(),
            (Self::Empty, value) | (value, Self::Empty) => value.clone(),
            (Self::Fields(left), Self::Fields(right)) => {
                let mut fields = BTreeMap::new();
                for key in left.keys().chain(right.keys()) {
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
        self.definite
            .entry(root)
            .or_default()
            .initialize(path, ty, types);
        self.possible
            .entry(root)
            .or_default()
            .initialize(path, ty, types);
    }
    pub fn merge(&self, other: &Self) -> Self {
        let combine = |left: &BTreeMap<usize, Init>, right: &BTreeMap<usize, Init>, union| {
            left.keys()
                .chain(right.keys())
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
        }
    }
}

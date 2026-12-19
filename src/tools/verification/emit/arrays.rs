use super::{
    Continuation, Continuations, Emitter, Expression, Name, Result, ReturnTo, Store, Type, indented,
};
use crate::check::ExpressionKind as E;
use std::cell::RefCell;

const LEAF_ELEMENTS: usize = 16;

type Fields<'a> = &'a [(usize, Expression)];

fn small_group(fields: Fields<'_>) -> bool {
    fields.len() <= 1
        || fields.len() <= LEAF_ELEMENTS
            && fields.iter().all(|(_, value)| match &value.kind {
                E::Bool(_) | E::Integer(_) | E::Void => true,
                E::Local(_) => matches!(value.ty, Type::Bool | Type::Integer(_) | Type::Void),
                E::Call(_, arguments) => arguments.is_empty(),
                _ => false,
            })
}

struct Region {
    entry: Name,
    store: Option<Store>,
    payload_type: String,
}

impl<'a, 'p> Emitter<'a, 'p> {
    fn array_type(&self, element: Type, length: usize) -> String {
        format!("(Zeo.FixedArray {} {length})", self.ty(element))
    }

    pub(super) fn array_elements(
        &mut self,
        fields: Fields<'_>,
        element: Type,
        store: Store,
        next: &Continuation<'_, 'a, 'p>,
    ) -> Result<String> {
        if small_group(fields) {
            self.array_leaf(fields, element, store, next)
        } else {
            let region = self.array_region(fields, element, store)?;
            self.resume_array(region, next)
        }
    }

    fn array_leaf(
        &mut self,
        fields: Fields<'_>,
        element: Type,
        store: Store,
        next: &Continuation<'_, 'a, 'p>,
    ) -> Result<String> {
        self.operand_sequence(
            fields.iter().map(|(_, value)| value),
            Vec::new(),
            store,
            &|emitter, store, values| {
                emitter.pure_typed(
                    &emitter.array_type(element, fields.len()),
                    &format!("⟨[{}], rfl⟩", values.join(", ")),
                    store,
                    next,
                )
            },
        )
    }

    // Return a segment and its updated store to its caller. Putting the next
    // segment in the preceding segment's continuation would still create a
    // linear chain of checked binds when Lean reduces the whole literal.
    fn array_region(&mut self, fields: Fields<'_>, element: Type, store: Store) -> Result<Region> {
        let outer = std::mem::replace(&mut self.return_to, ReturnTo::ArrayRegion);
        let region = self.lower_array_region(fields, element, store);
        self.return_to = outer;
        region
    }

    fn lower_array_region(
        &mut self,
        fields: Fields<'_>,
        element: Type,
        store: Store,
    ) -> Result<Region> {
        let entry = self.definitions.continuation();
        let finish = Continuations::default();
        let array_type = self.array_type(element, fields.len());
        let deliver = |emitter: &mut Self, store, value: String| {
            finish.call_typed(emitter, store, Some((array_type.clone(), &value)))
        };
        let body = if small_group(fields) {
            self.array_leaf(fields, element, store, &deliver)?
        } else {
            let (left, right) = fields.split_at(fields.len() / 2);
            let left = self.array_region(left, element, store)?;
            self.resume_array(left, &|emitter, store, lhs| {
                let right = emitter.array_region(right, element, store)?;
                emitter.resume_array(right, &|emitter, store, rhs| {
                    emitter.pure_typed(
                        &array_type,
                        &format!("Zeo.FixedArray.append {lhs} {rhs}"),
                        store,
                        &deliver,
                    )
                })
            })?
        };
        let layout = RefCell::new(None);
        finish.lower(self, &|emitter, store, value| {
            let mut values = vec![value.expect("array region result")];
            let mut types = vec![array_type.clone()];
            for (&id, local) in &store {
                for (path, slot) in &local.slots {
                    values.push(slot.clone());
                    types.push(emitter.slot_type(id, local.ty, path)?);
                }
            }
            let payload = if values.len() == 1 {
                values.pop().expect("array region result")
            } else {
                format!("⟨{}⟩", values.join(", "))
            };
            layout.replace(Some((store, types.join(" × "))));
            Ok(format!(".ok (.inr {payload})"))
        })?;
        let (store, payload_type) = match layout.into_inner() {
            Some((store, ty)) => (Some(store), ty),
            None => (None, "Empty".into()),
        };
        let result = self.closure.program.functions[self.index].result;
        self.definitions.define(entry, Vec::new(), body);
        self.definitions.type_region(
            entry,
            self.computation_type(&format!("(Sum {} ({payload_type}))", self.ty(result))),
        );
        Ok(Region {
            entry,
            store,
            payload_type,
        })
    }

    fn resume_array(&mut self, region: Region, next: &Continuation<'_, 'a, 'p>) -> Result<String> {
        let payload = self.definitions.value("segment", region.payload_type);
        let body = if let Some(mut store) = region.store {
            let count = store.values().map(|local| local.slots.len()).sum::<usize>();
            let mut rest = payload.to_string();
            let array = if count == 0 {
                rest.clone()
            } else {
                format!("{rest}.1")
            };
            let slots = store
                .values_mut()
                .flat_map(|local| local.slots.values_mut());
            for (index, slot) in slots.enumerate() {
                rest.push_str(".2");
                *slot = if index + 1 == count {
                    rest.clone()
                } else {
                    format!("{rest}.1")
                };
            }
            next(self, store, array)?
        } else {
            format!("nomatch {payload}")
        };
        let returned = self.value(
            "returned",
            self.closure.program.functions[self.index].result,
        );
        if self.recursive() {
            let matched = format!(
                "fun\n| .inl {} => {}\n| .inr {} =>\n{}",
                returned.binder(),
                self.return_to.success(&returned.to_string()),
                payload.binder(),
                indented(&body),
            );
            return Ok(format!(
                "Zeo.Recursion.Step.bind ({} ()) ({matched})",
                region.entry,
            ));
        }
        let failure = self.definitions.value("failure", "Zeo.Failure".into());
        let unmet = if self.observing_call() {
            "\n| .unmet => .unmet"
        } else {
            ""
        };
        Ok(format!(
            "match {} () with{unmet}\n| .failed {} => .failed {failure}\n| .ok (.inl {}) => {}\n| .ok (.inr {}) =>\n{}",
            region.entry,
            failure.binder(),
            returned.binder(),
            self.return_to.success(&returned.to_string()),
            payload.binder(),
            indented(&body)
        ))
    }
}

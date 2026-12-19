use super::{Continuations, Emitter, Result, ReturnTo, Store, branch};
use crate::check::{Expression, Statement, Type};
use crate::verification::{LoopEntry, LoopSlot};
use std::cell::RefCell;
use std::fmt::Write as _;

pub(in crate::verification) type Parts<'a> = (
    &'a [Statement],
    &'a Expression,
    &'a [Statement],
    &'a [Statement],
);

pub(in crate::verification) fn split_loop(body: &[Statement]) -> Option<Parts<'_>> {
    let index = body
        .iter()
        .position(|stmt| matches!(stmt, Statement::While { .. }))?;
    let (before, rest) = body.split_at(index);
    let (
        Statement::While {
            condition, body, ..
        },
        after,
    ) = rest.split_first()?
    else {
        unreachable!("located checked while");
    };
    Some((before, condition, body, after))
}

struct State {
    name: String,
    // None denotes an unreachable program point. A reachable point may have
    // zero initialized slots, and still contains the binding layout.
    layout: Option<Store>,
}

fn field(id: usize, path: &[usize]) -> String {
    let mut field = format!("slot_{id}");
    for index in path {
        let _ = write!(field, "_{index}");
    }
    field
}

fn constructor(values: &[String]) -> String {
    if values.is_empty() {
        "()".into()
    } else {
        format!("⟨{}⟩", values.join(", "))
    }
}

impl State {
    fn slots(&self) -> impl Iterator<Item = (usize, Type, &[usize])> {
        self.layout.iter().flatten().flat_map(|(&id, local)| {
            local
                .slots
                .keys()
                .map(move |path| (id, local.ty, path.as_slice()))
        })
    }

    fn pack(&self, emitter: &Emitter<'_, '_>, store: &Store) -> Result<String> {
        let mut values = Vec::new();
        for (id, _, path) in self.slots() {
            values.push(emitter.read(store, id, path)?);
        }
        Ok(constructor(&values))
    }

    fn unpack(&self, value: &str) -> Option<Store> {
        let mut store = self.layout.clone()?;
        for (&id, local) in &mut store {
            for (path, slot) in &mut local.slots {
                *slot = format!("{value}.{}", field(id, path));
            }
        }
        Some(store)
    }

    fn declare(&self, emitter: &Emitter<'_, '_>, out: &mut String) -> Result<Vec<LoopSlot>> {
        let name = &self.name;
        let slots = self
            .slots()
            .map(|(binding, ty, path)| {
                Ok(LoopSlot {
                    lean_name: field(binding, path),
                    binding,
                    field_path: path.to_vec(),
                    ty: emitter.closure.type_ref(emitter.path_type(ty, path)?),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        if slots.is_empty() {
            let ty = if self.layout.is_some() {
                "Unit"
            } else {
                "Empty"
            };
            let _ = writeln!(out, "abbrev {name} := {ty}\n");
        } else {
            let _ = writeln!(out, "structure {name} where");
            for slot in &slots {
                let _ = writeln!(out, "  {} : {}", slot.lean_name, slot.ty.lean);
            }
            out.push('\n');
        }
        Ok(slots)
    }
}

fn capture(
    point: &Continuations,
    emitter: &mut Emitter<'_, '_>,
    constructor_name: &str,
) -> Result<Option<Store>> {
    let layout = RefCell::new(None);
    point.lower(emitter, &|_, store, _| {
        let values: Vec<_> = store
            .values()
            .flat_map(|local| local.slots.values().cloned())
            .collect();
        layout.replace(Some(store));
        Ok(format!(".ok ({constructor_name} {})", constructor(&values)))
    })?;
    Ok(layout.into_inner())
}

impl Emitter<'_, '_> {
    pub(super) fn loop_function(
        &mut self,
        (before, condition, loop_body, after): Parts<'_>,
    ) -> Result<(String, LoopEntry)> {
        let function = &self.closure.program.functions[self.index];
        let root = self.closure.function_name(self.index);
        let mut header = State {
            name: format!("{root}_header"),
            layout: None,
        };
        let mut exit = State {
            name: format!("{root}_exit"),
            layout: None,
        };
        let result = self.ty(function.result);
        let step_name = format!("{root}_step");
        let finish_name = format!("{root}_finish");
        self.return_to = ReturnTo::LoopStart;
        let (params, store) = self.parameters();
        let entry = Continuations::default();
        let start = self.statements(before, store, &|emitter, store, ()| {
            entry.call(emitter, store, None)
        })?;
        header.layout = capture(&entry, self, ".inr")?;
        let start = self.render_part(
            &root,
            &format!("Zeo.Outcome (Sum ({result}) {})", header.name),
            &params,
            &start,
        )?;

        self.return_to = ReturnTo::LoopStep;
        let state = self.definitions.value("state", header.name.clone());
        let leave = Continuations::default();
        let step = if let Some(store) = header.unpack(&state.to_string()) {
            self.expression(condition, store, &|emitter, store, guard| {
                let back =
                    emitter.block(loop_body, None, store.clone(), &|emitter, store, _| {
                        Ok(format!(".ok (.again {})", header.pack(emitter, &store)?))
                    })?;
                let done = leave.call(emitter, store, None)?;
                Ok(branch(&guard, &back, &done))
            })?
        } else {
            format!("nomatch {state}")
        };
        exit.layout = capture(&leave, self, ".exit")?;
        let step = self.render_part(
            &step_name,
            &format!(
                "Zeo.Outcome (Zeo.Loop.Control {} {} ({result}))",
                header.name, exit.name
            ),
            &[state],
            &step,
        )?;

        self.return_to = ReturnTo::Function;
        let state = self.definitions.value("state", exit.name.clone());
        let finish = if let Some(store) = exit.unpack(&state.to_string()) {
            self.statements(after, store, &|emitter, _, ()| emitter.fallthrough())?
        } else {
            format!("nomatch {state}")
        };
        let finish = self.render_part(&finish_name, &self.outcome_type(), &[state], &finish)?;

        let mut out = String::new();
        let header_slots = header.declare(self, &mut out)?;
        let exit_slots = exit.declare(self, &mut out)?;
        out.push_str(&start);
        out.push_str(&step);
        out.push_str(&finish);
        Ok((
            out,
            LoopEntry {
                condition_offset: condition.source_offset.unwrap_or(function.offset),
                header_type: header.name,
                exit_type: exit.name,
                header_slots,
                exit_slots,
                step: step_name,
                finish: finish_name,
            },
        ))
    }

    fn render_part(
        &mut self,
        root: &str,
        outcome: &str,
        params: &[super::Name],
        body: &str,
    ) -> Result<String> {
        std::mem::take(&mut self.definitions)
            .render(root, outcome, params, body)
            .map_err(|error| self.error(error))
    }
}

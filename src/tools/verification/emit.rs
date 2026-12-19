use super::closure::Closure;
use super::integer::{self, Operation};
use super::lift::{Definitions, Name};
use super::{Failure, TypeShape, locate};
use crate::aggregate::{EnumerationKind, Shape};
use crate::arithmetic::convert::Mode;
use crate::check::{Arm, Expression, ExpressionKind as E, Statement as S, Type};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

mod arrays;
mod loops;
pub(super) use loops::split_loop;

type Result<T> = std::result::Result<T, Failure>;

pub(super) fn model(closure: &Closure<'_>) -> Result<(String, BTreeMap<usize, super::LoopEntry>)> {
    let mut out = String::from("import Zeo\n\n");
    for entry in closure.type_entries() {
        match entry.shape {
            TypeShape::Record { fields } | TypeShape::VariantPayload { fields } => {
                let _ = writeln!(out, "structure {} where", entry.ty.lean);
                for field in fields {
                    let _ = writeln!(out, "  {} : {}", field.lean_name, field.ty.lean);
                }
            }
            TypeShape::Enum { variants } => {
                let _ = writeln!(out, "inductive {} where", entry.ty.lean);
                for variant in variants {
                    let _ = write!(out, "  | {}", variant.lean_name);
                    if let Some(payload) = variant.payload {
                        let _ = write!(out, " (payload : {})", payload.lean);
                    }
                    out.push('\n');
                }
            }
            TypeShape::Option { .. }
            | TypeShape::Array { .. }
            | TypeShape::ReadOnlySlice { .. } => continue,
        }
        out.push_str("  deriving DecidableEq, Repr\n\n");
    }
    let mut loops = BTreeMap::new();
    for &index in &closure.functions {
        let mut emitter = Emitter {
            closure,
            index,
            definitions: Definitions::default(),
            return_to: ReturnTo::Function,
            probes: None,
        };
        let function = &closure.program.functions[index];
        if let Some(parts) = split_loop(S::reachable_prefix(&function.body)) {
            let (model, entry) = emitter.loop_function(parts)?;
            out.push_str(&model);
            loops.insert(index, entry);
        } else {
            out.push_str(&emitter.function(&closure.function_name(index))?);
        }
    }
    Ok((out, loops))
}

// Each binding maps disjoint field paths to values. An empty path denotes an
// initialized whole value. Missing paths carry no value in the generated term.
#[derive(Clone)]
struct Local {
    ty: Type,
    slots: BTreeMap<Vec<usize>, String>,
}

impl Local {
    fn ready(ty: Type, value: String) -> Self {
        Self {
            ty,
            slots: BTreeMap::from([(Vec::new(), value)]),
        }
    }
}

type Store = BTreeMap<usize, Local>;
type Continuation<'c, 'a, 'p, T = String> =
    dyn Fn(&mut Emitter<'a, 'p>, Store, T) -> Result<String> + 'c;

struct Emitter<'a, 'p> {
    closure: &'a Closure<'p>,
    index: usize,
    definitions: Definitions,
    return_to: ReturnTo,
    probes: Option<ProbeMode<'a>>,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct CallSite {
    pub offset: usize,
    pub callee: usize,
}

enum ProbeMode<'a> {
    Discover(&'a RefCell<BTreeSet<CallSite>>),
    Check(CallSite),
}

/// Emit one observation for each direct call. Each observation changes only
/// that call, so another missing precondition cannot hide a later violation.
pub(super) fn probes(
    closure: &Closure<'_>,
    index: usize,
) -> Result<Vec<(CallSite, String, String)>> {
    let sites = RefCell::new(BTreeSet::new());
    let mut emitter = Emitter {
        closure,
        index,
        definitions: Definitions::default(),
        return_to: ReturnTo::Function,
        probes: Some(ProbeMode::Discover(&sites)),
    };
    emitter.function(&closure.function_name(index))?;
    sites
        .into_inner()
        .into_iter()
        .enumerate()
        .map(|(ordinal, site)| {
            let name = format!("{}.contractCall{ordinal}", closure.function_name(index));
            let mut emitter = Emitter {
                closure,
                index,
                definitions: Definitions::default(),
                return_to: ReturnTo::Function,
                probes: Some(ProbeMode::Check(site)),
            };
            let body = emitter.function(&name)?;
            Ok((site, name, body))
        })
        .collect()
}

enum ReturnTo {
    Function,
    LoopStart,
    LoopStep,
    ArrayRegion,
}

impl ReturnTo {
    fn success(&self, term: &str) -> String {
        match self {
            Self::Function => format!(".ok {term}"),
            Self::LoopStart | Self::ArrayRegion => format!(".ok (.inl {term})"),
            Self::LoopStep => format!(".ok (.returned {term})"),
        }
    }
}

fn indented(term: &str) -> String {
    let mut out = String::with_capacity(term.len());
    for line in term.lines() {
        let _ = writeln!(out, "  {line}");
    }
    out.pop();
    out
}

fn branch(condition: &str, yes: &str, no: &str) -> String {
    format!(
        "if {condition} then\n{}\nelse\n{}",
        indented(yes),
        indented(no)
    )
}

fn project(value: &str, path: &[usize]) -> String {
    let mut term = format!("({value})");
    for index in path {
        let _ = write!(term, ".field_{index}");
    }
    term
}

pub(super) fn shared_array_borrow(reference: &Expression) -> Option<&Expression> {
    match &reference.kind {
        E::Reference(inner, _) if inner.ty == reference.ty => shared_array_borrow(inner),
        E::Borrow(base) => Some(base),
        _ => None,
    }
}

impl<'a, 'p> Emitter<'a, 'p> {
    fn place(&self, value: &Expression) -> Option<(usize, Vec<usize>)> {
        self.closure.place(self.index, value)
    }

    fn borrowed_owner(&self, id: usize) -> bool {
        self.closure.borrowed_owner(self.index, id)
    }

    fn allocate(&self, id: usize, value: String) -> String {
        if self.borrowed_owner(id) {
            format!("(Zeo.Memory.Allocation.create {id} {value})")
        } else {
            value
        }
    }

    fn slot_type(&self, id: usize, ty: Type, path: &[usize]) -> Result<String> {
        let ty = self.ty(self.path_type(ty, path)?);
        Ok(if self.borrowed_owner(id) {
            debug_assert!(path.is_empty());
            format!("(Zeo.Memory.Allocation {id} {ty})")
        } else {
            ty
        })
    }

    fn parameters(&mut self) -> (Vec<Name>, Store) {
        let mut parameters = Vec::new();
        let mut store = Store::new();
        for &(id, ty) in &self.closure.program.functions[self.index].parameters {
            let name = self.value("arg", ty);
            parameters.push(name);
            store.insert(id, Local::ready(ty, self.allocate(id, name.to_string())));
        }
        (parameters, store)
    }

    fn fallthrough(&self) -> Result<String> {
        if self.closure.program.functions[self.index].result == Type::Void {
            Ok(self.return_to.success("()"))
        } else {
            Err(self.error("non-unit function can fall through"))
        }
    }

    fn function(&mut self, name: &str) -> Result<String> {
        let (parameters, store) = self.parameters();
        let body = self.statements(
            &self.closure.program.functions[self.index].body,
            store,
            &|emitter, _, ()| emitter.fallthrough(),
        )?;
        self.definitions
            .render(name, &self.outcome_type(), &parameters, &body)
            .map_err(|error| self.error(error))
    }

    fn error(&self, message: &str) -> Failure {
        let f = &self.closure.program.functions[self.index];
        locate(
            self.closure.project,
            f.file,
            f.offset,
            format!("Lean export: {message}"),
        )
    }

    fn ty(&self, ty: Type) -> String {
        self.closure.type_ref(ty).lean
    }

    fn outcome_type(&self) -> String {
        self.computation_type(&self.ty(self.closure.program.functions[self.index].result))
    }

    fn recursive(&self) -> bool {
        self.closure.recursive_calls.contains_key(&self.index)
    }

    fn computation_type(&self, value: &str) -> String {
        if self.recursive() {
            let function = &self.closure.program.functions[self.index];
            let args = function
                .parameters
                .iter()
                .map(|&(_, ty)| self.ty(ty))
                .collect::<Vec<_>>();
            let domain = if args.is_empty() {
                "Unit".into()
            } else {
                args.join(" × ")
            };
            format!(
                "Zeo.Recursion.Step ({domain}) {} {value}",
                self.ty(function.result)
            )
        } else {
            let outcome = if self.observing_call() {
                "Zeo.ContractObservation"
            } else {
                "Zeo.Outcome"
            };
            format!("{outcome} {value}")
        }
    }

    fn observing_call(&self) -> bool {
        matches!(self.probes, Some(ProbeMode::Check(_)))
    }

    fn value(&mut self, stem: &str, ty: Type) -> Name {
        self.definitions.value(stem, self.ty(ty))
    }

    fn pure(
        &mut self,
        ty: Type,
        term: &str,
        store: Store,
        next: &Continuation<'_, 'a, 'p>,
    ) -> Result<String> {
        self.pure_typed(&self.ty(ty), term, store, next)
    }

    fn pure_typed(
        &mut self,
        ty: &str,
        term: &str,
        store: Store,
        next: &Continuation<'_, 'a, 'p>,
    ) -> Result<String> {
        let name = self.definitions.value("value", ty.to_owned());
        let body = next(self, store, name.to_string())?;
        Ok(format!("let {} : {ty} := {term}\n{body}", name.binder()))
    }

    fn fallible(
        &mut self,
        ty: Type,
        term: &str,
        store: Store,
        next: &Continuation<'_, 'a, 'p>,
    ) -> Result<String> {
        let bind = if self.recursive() {
            "Zeo.Recursion.Step.fromOutcome"
        } else if self.observing_call() {
            "Zeo.ContractObservation.bindOutcome"
        } else {
            "Zeo.Outcome.bind"
        };
        self.bind_result(ty, &format!("{bind} ({term})"), store, next)
    }

    fn bind_result(
        &mut self,
        ty: Type,
        application: &str,
        store: Store,
        next: &Continuation<'_, 'a, 'p>,
    ) -> Result<String> {
        let name = self.value("value", ty);
        let body = next(self, store, name.to_string())?;
        Ok(format!(
            "{application} fun {} =>\n{}",
            name.binder(),
            indented(&body)
        ))
    }

    fn operation(
        &mut self,
        ty: Type,
        op: Operation,
        store: Store,
        next: &Continuation<'_, 'a, 'p>,
    ) -> Result<String> {
        match op {
            Operation::Pure(term) => self.pure(ty, &term, store, next),
            Operation::Fallible(term) => self.fallible(ty, &term, store, next),
        }
    }

    fn statements(
        &mut self,
        body: &[S],
        store: Store,
        next: &Continuation<'_, 'a, 'p, ()>,
    ) -> Result<String> {
        let body = S::reachable_prefix(body);
        match body {
            [] => return next(self, store, ()),
            [stmt] => return self.statement(stmt, store, next),
            _ => {}
        }
        let points: Vec<_> = body.iter().map(|_| Continuations::default()).collect();
        let entry = points[0].call(self, store, None)?;
        for (index, stmt) in body.iter().enumerate() {
            points[index].lower(self, &|emitter, store, _| {
                emitter.statement(stmt, store, &|emitter, store, ()| {
                    if let Some(after) = points.get(index + 1) {
                        after.call(emitter, store, None)
                    } else {
                        next(emitter, store, ())
                    }
                })
            })?;
        }
        Ok(entry)
    }

    fn statement(
        &mut self,
        stmt: &S,
        store: Store,
        more: &Continuation<'_, 'a, 'p, ()>,
    ) -> Result<String> {
        match stmt {
            S::Local(id, _) if self.closure.local_borrow(self.index, *id).is_some() => {
                let loan = self
                    .closure
                    .local_borrow(self.index, *id)
                    .expect("local borrow");
                // The loan carries a checked slot identity, never a copy of its contents.
                self.read(&store, loan.owner, &[])?;
                more(self, store, ())
            }
            S::Local(id, value) => self.expression(value, store, &|emitter, mut store, term| {
                store.insert(*id, Local::ready(value.ty, emitter.allocate(*id, term)));
                more(emitter, store, ())
            }),
            S::Uninitialized(id, ty) => {
                let mut store = store;
                store.insert(
                    *id,
                    Local {
                        ty: *ty,
                        slots: BTreeMap::new(),
                    },
                );
                more(self, store, ())
            }
            S::Expression(value) => {
                self.expression(value, store, &|emitter, store, _| more(emitter, store, ()))
            }
            S::Return {
                value: Some(value), ..
            } => self.expression(value, store, &|emitter, _, term| {
                Ok(emitter.return_to.success(&term))
            }),
            S::Return { value: None, .. } => Ok(self.return_to.success("()")),
            S::Block(block) => self.block(block, None, store, &|emitter, store, _| {
                more(emitter, store, ())
            }),
            S::If(condition, yes, no) => self.conditional(
                condition,
                (yes, None),
                (no, None),
                Type::Void,
                store,
                &|emitter, store, _| more(emitter, store, ()),
            ),
            S::Match { value, arms, .. } => {
                self.match_expression(value, arms, Type::Void, store, &|emitter, store, _| {
                    more(emitter, store, ())
                })
            }
            _ => Err(self.error("unsupported checked statement after dependency discovery")),
        }
    }

    fn block(
        &mut self,
        body: &[S],
        tail: Option<&Expression>,
        store: Store,
        next: &Continuation<'_, 'a, 'p>,
    ) -> Result<String> {
        let outer: Vec<_> = store.keys().copied().collect();
        let leave = |emitter: &mut Self, mut store: Store, value| {
            store.retain(|id, _| outer.binary_search(id).is_ok());
            next(emitter, store, value)
        };
        self.statements(body, store, &|emitter, store, ()| {
            if let Some(tail) = tail {
                emitter.expression(tail, store, &leave)
            } else {
                leave(emitter, store, "()".into())
            }
        })
    }

    fn operands(
        &mut self,
        args: &[Expression],
        store: Store,
        next: &Continuation<'_, 'a, 'p, Vec<String>>,
    ) -> Result<String> {
        self.operand_sequence(args.iter(), Vec::new(), store, next)
    }

    fn operand_sequence<'b>(
        &mut self,
        mut args: impl Iterator<Item = &'b Expression> + Clone,
        values: Vec<String>,
        store: Store,
        next: &Continuation<'_, 'a, 'p, Vec<String>>,
    ) -> Result<String> {
        if let Some(arg) = args.next() {
            self.expression(arg, store, &|emitter, store, name| {
                let mut values = values.clone();
                values.push(name);
                emitter.operand_sequence(args.clone(), values, store, next)
            })
        } else {
            next(self, store, values)
        }
    }

    fn expression(
        &mut self,
        expression: &Expression,
        store: Store,
        next: &Continuation<'_, 'a, 'p>,
    ) -> Result<String> {
        let ty = expression.ty;
        match &expression.kind {
            E::Void => next(self, store, "()".into()),
            E::Bool(value) => self.pure(ty, if *value { "true" } else { "false" }, store, next),
            E::Integer(value) => self.pure(ty, &integer::literal(ty, value), store, next),
            E::Local(_) | E::Field(..) | E::Deref(_) if self.place(expression).is_some() => {
                let (id, path) = self.place(expression).expect("resolved place");
                let term = self.read(&store, id, &path)?;
                self.pure(ty, &term, store, next)
            }
            E::Field(base, index) => self.expression(base, store, &|emitter, store, value| {
                emitter.pure(ty, &project(&value, &[*index]), store, next)
            }),
            E::Index(base, index, _) => {
                let read = |emitter: &mut Self, store, array, index| {
                    emitter.fallible(
                        ty,
                        &format!("Zeo.FixedArray.get {array} (Zeo.toInt {index})"),
                        store,
                        next,
                    )
                };
                if let Some((id, path)) = self.place(base) {
                    // Native place lowering evaluates the index before loading the element.
                    self.expression(index, store, &|emitter, store, index| {
                        let array = emitter.read(&store, id, &path)?;
                        read(emitter, store, array, index)
                    })
                } else {
                    self.expression(base, store, &|emitter, store, array| {
                        emitter.expression(index, store, &|emitter, store, index| {
                            read(emitter, store, array.clone(), index)
                        })
                    })
                }
            }
            E::SliceIndex(base, index) => self.expression(base, store, &|emitter, store, slice| {
                emitter.expression(index, store, &|emitter, store, index| {
                    emitter.fallible(
                        ty,
                        &format!("Zeo.ReadOnlySlice.get {slice} (Zeo.toInt {index})"),
                        store,
                        next,
                    )
                })
            }),
            E::Memory(op, args) => self.sequence_operation(*op, args, ty, store, next),
            E::Reference(inner, _) => self.expression(inner, store, next),
            E::Discard(inner) => self.expression(inner, store, &|emitter, store, _| {
                next(emitter, store, "()".into())
            }),
            E::Not(inner) => self.expression(inner, store, &|emitter, store, value| {
                emitter.pure(ty, &format!("!{value}"), store, next)
            }),
            E::Unary(op, inner) => self.expression(inner, store, &|emitter, store, value| {
                let operation = if op == "-" {
                    integer::Primitive::trap("neg", &[&value])
                } else {
                    Operation::Pure(format!("Zeo.Word.bitNot {value}"))
                };
                emitter.operation(ty, operation, store, next)
            }),
            E::Binary(op, left, right) if matches!(op.as_str(), "&&" | "||") => {
                self.expression(left, store, &|emitter, store, condition| {
                    emitter.join(ty, next, &|emitter, merge| {
                        let rhs = emitter.expression(right, store.clone(), merge)?;
                        let shortcut = merge(
                            emitter,
                            store.clone(),
                            if op == "&&" { "false" } else { "true" }.into(),
                        )?;
                        let (yes, no) = if op == "&&" {
                            (rhs, shortcut)
                        } else {
                            (shortcut, rhs)
                        };
                        Ok(branch(&condition, &yes, &no))
                    })
                })
            }
            E::Binary(op, left, right) => self.expression(left, store, &|emitter, store, a| {
                emitter.expression(right, store, &|emitter, store, b| {
                    emitter.operation(ty, integer::binary(op, left.ty, &a, &b), store, next)
                })
            }),
            E::Call(index, args) => self.operands(args, store, &|emitter, store, terms| {
                if *index == emitter.index {
                    let offset = expression
                        .source_offset
                        .expect("validated recursive call offset");
                    let arguments = match terms.as_slice() {
                        [] => "()".into(),
                        [argument] => argument.clone(),
                        _ => format!("⟨{}⟩", terms.join(", ")),
                    };
                    let call = format!("Zeo.Recursion.Step.call {offset} {arguments}");
                    return emitter.bind_result(ty, &call, store, next);
                }
                let name = emitter.closure.function_name(*index);
                let args = terms.join(" ");
                let call = format!("{name} {args}");
                if let Some(mode) = &emitter.probes
                    && emitter.closure.program.functions[*index]
                        .contracts
                        .iter()
                        .any(|clause| clause.kind == crate::check::ContractKind::Requires)
                {
                    let site = CallSite {
                        offset: expression.source_offset.ok_or_else(|| {
                            emitter.error("contract call must have a checked source location")
                        })?,
                        callee: *index,
                    };
                    match mode {
                        ProbeMode::Discover(sites) => {
                            sites.borrow_mut().insert(site);
                        }
                        ProbeMode::Check(selected) if *selected == site => {
                            let met = emitter.fallible(ty, &call, store, next)?;
                            return Ok(branch(&format!("{name}.pre {args}"), &met, ".unmet"));
                        }
                        ProbeMode::Check(_) => {}
                    }
                }
                emitter.fallible(ty, &call, store, next)
            }),
            E::Numeric(name, args) => self.operands(args, store, &|emitter, store, terms| {
                let arguments: Vec<_> = terms.iter().map(String::as_str).collect();
                let operation = match (name.as_str(), arguments.as_slice()) {
                    ("is_ok", [value]) => Operation::Pure(format!("Option.isSome {value}")),
                    ("value_or", [value, fallback]) => {
                        Operation::Pure(format!("Option.getD {value} {fallback}"))
                    }
                    _ => integer::Primitive::parse(name)
                        .expect("validated numeric operation")
                        .apply(&arguments),
                };
                emitter.operation(ty, operation, store, next)
            }),
            E::Convert(mode, target, inner) => {
                self.expression(inner, store, &|emitter, store, value| {
                    let crate::arithmetic::convert::Number::Integer(target) = target else {
                        return Err(emitter.error("unresolved integer destination"));
                    };
                    let dest = integer::int_type(*target);
                    let op = match mode {
                        Mode::Exact => Operation::Pure(format!("Zeo.Word.exact {dest} {value}")),
                        Mode::Assert => {
                            Operation::Fallible(format!("Zeo.Word.assertExact {dest} {value}"))
                        }
                        Mode::Truncate => {
                            Operation::Pure(format!("Zeo.Word.truncate {dest} {value}"))
                        }
                        Mode::Round(_) => return Err(emitter.error("unsupported rounding mode")),
                    };
                    emitter.operation(ty, op, store, next)
                })
            }
            E::ConvertedLiteral(mode, value, failed, _) => {
                self.expression(value, store, &|emitter, store, value| match mode {
                    Mode::Exact => emitter.pure(
                        ty,
                        &if *failed {
                            "none".into()
                        } else {
                            format!("some {value}")
                        },
                        store,
                        next,
                    ),
                    Mode::Assert if *failed => Ok(".failed .numericConversionFailed".into()),
                    Mode::Assert | Mode::Truncate => next(emitter, store, value),
                    Mode::Round(_) => Err(emitter.error("unsupported rounding mode")),
                })
            }
            E::Assign(lhs, rhs) | E::CompoundAssign(_, lhs, rhs) => {
                if let E::Index(base, index, _) = &lhs.kind {
                    return self.array_assignment(expression, base, index, rhs, store, next);
                }
                let (id, path) = self
                    .place(lhs)
                    .ok_or_else(|| self.error("unresolved assignment destination"))?;
                self.expression(rhs, store, &|emitter, store, rhs| {
                    let commit = |emitter: &mut Self, mut store, value| {
                        emitter.write_place(&mut store, id, &path, value)?;
                        next(emitter, store, "()".into())
                    };
                    if let E::CompoundAssign(op, ..) = &expression.kind {
                        let old = emitter.read(&store, id, &path)?;
                        emitter.pure(lhs.ty, &old, store, &|emitter, store, old| {
                            emitter.operation(
                                lhs.ty,
                                integer::binary(op, lhs.ty, &old, &rhs),
                                store,
                                &commit,
                            )
                        })
                    } else {
                        commit(emitter, store, rhs)
                    }
                })
            }
            E::Aggregate(fields) => {
                if let Some((element, _)) = self.closure.array_parts(ty) {
                    self.array_elements(fields, element, store, next)
                } else {
                    self.constructor_operands(fields, store, &|emitter, store, values| {
                        emitter.pure(ty, &emitter.record(ty, &values), store, next)
                    })
                }
            }
            E::Repeat(value, length) => self.expression(value, store, &|emitter, store, value| {
                emitter.pure(
                    ty,
                    &format!("Zeo.FixedArray.replicate {value} {length}"),
                    store,
                    next,
                )
            }),
            E::Variant(tag, payload) => self.variant(ty, *tag, payload.as_deref(), store, next),
            E::If {
                condition,
                yes,
                no,
                selected,
                ..
            } => {
                if *selected {
                    self.block(&yes.statements, yes.tail.as_deref(), store, next)
                } else {
                    self.conditional(
                        condition,
                        (&yes.statements, yes.tail.as_deref()),
                        (&no.statements, no.tail.as_deref()),
                        ty,
                        store,
                        next,
                    )
                }
            }
            E::Match { value, arms, .. } => self.match_expression(value, arms, ty, store, next),
            _ => Err(self.error("unsupported checked expression after dependency discovery")),
        }
    }

    fn array_assignment(
        &mut self,
        assignment: &Expression,
        base: &Expression,
        index: &Expression,
        rhs: &Expression,
        store: Store,
        next: &Continuation<'_, 'a, 'p>,
    ) -> Result<String> {
        let (id, path) = self
            .place(base)
            .ok_or_else(|| self.error("unresolved owned array assignment destination"))?;
        let (element, _) = self
            .closure
            .array_parts(base.ty)
            .expect("validated owned array");
        self.expression(rhs, store, &|emitter, store, value| {
            emitter.expression(index, store, &|emitter, store, index| {
                let array = emitter.read(&store, id, &path)?;
                let index = format!("(Zeo.toInt {index})");
                let commit = |emitter: &mut Self, store, updated| {
                    emitter.fallible(
                        base.ty,
                        &format!("Zeo.FixedArray.set {array} {index} {updated}"),
                        store,
                        &|emitter, mut store, result| {
                            emitter.write_place(&mut store, id, &path, result)?;
                            next(emitter, store, "()".into())
                        },
                    )
                };
                if let E::CompoundAssign(op, ..) = &assignment.kind {
                    emitter.fallible(
                        element,
                        &format!("Zeo.FixedArray.get {array} {index}"),
                        store,
                        &|emitter, store, old| {
                            emitter.operation(
                                element,
                                integer::binary(op, element, &old, &value),
                                store,
                                &commit,
                            )
                        },
                    )
                } else {
                    commit(emitter, store, value.clone())
                }
            })
        })
    }

    fn sequence_operation(
        &mut self,
        op: crate::memory::Operation,
        args: &[Expression],
        ty: Type,
        store: Store,
        next: &Continuation<'_, 'a, 'p>,
    ) -> Result<String> {
        use crate::memory::Operation as Op;
        match (op, args) {
            (Op::SliceFromArray { .. }, [reference]) => {
                let Some(base) = shared_array_borrow(reference) else {
                    return Err(self.error("unresolved read-only slice provenance"));
                };
                self.expression(base, store, &|emitter, store, array| {
                    emitter.pure(
                        ty,
                        &format!("Zeo.ReadOnlySlice.ofArray {array} (by decide)"),
                        store,
                        next,
                    )
                })
            }
            (Op::Length, [slice]) => self.expression(slice, store, &|emitter, store, slice| {
                emitter.pure(
                    ty,
                    &format!("Zeo.ReadOnlySlice.lengthWord {slice} (by decide)"),
                    store,
                    next,
                )
            }),
            (Op::Subslice, _) => self.operands(args, store, &|emitter, store, terms| {
                emitter.fallible(
                    ty,
                    &format!(
                        "Zeo.ReadOnlySlice.sub {} (Zeo.toInt {}).toNat (Zeo.toInt {}).toNat",
                        terms[0], terms[1], terms[2]
                    ),
                    store,
                    next,
                )
            }),
            _ => Err(self.error("unsupported memory operation after dependency discovery")),
        }
    }
}

type Block<'a> = (&'a [S], Option<&'a Expression>);
type ReadyPaths = Vec<(usize, Vec<usize>)>;

// A worklist entry represents one program point for one initialization
// state. Calls created by different predecessors share this continuation.
#[derive(Default)]
struct Continuations(RefCell<BTreeMap<ReadyPaths, PendingContinuation>>);

struct PendingContinuation {
    name: Name,
    parameters: Vec<Name>,
    store: Store,
    value: Option<(String, Name)>,
}

impl Continuations {
    fn call(
        &self,
        emitter: &mut Emitter<'_, '_>,
        store: Store,
        value: Option<(Type, &str)>,
    ) -> Result<String> {
        let value = value.map(|(ty, term)| (emitter.ty(ty), term));
        self.call_typed(emitter, store, value)
    }

    fn call_typed(
        &self,
        emitter: &mut Emitter<'_, '_>,
        mut store: Store,
        value: Option<(String, &str)>,
    ) -> Result<String> {
        let paths: ReadyPaths = store
            .iter()
            .flat_map(|(&id, local)| local.slots.keys().map(move |path| (id, path.clone())))
            .collect();
        let arguments: Vec<_> = value
            .iter()
            .map(|(_, value)| (*value).to_owned())
            .chain(
                store
                    .values()
                    .flat_map(|local| local.slots.values().cloned()),
            )
            .collect();
        let mut entries = self.0.borrow_mut();
        let name = if let Some(entry) = entries.get(&paths) {
            entry.name
        } else {
            let name = emitter.definitions.continuation();
            let mut parameters = Vec::new();
            let value = value.map(|(ty, _)| {
                let name = emitter.definitions.value("result", ty.clone());
                parameters.push(name);
                (ty, name)
            });
            for (&id, local) in &mut store {
                for (path, term) in &mut local.slots {
                    let ty = emitter.slot_type(id, local.ty, path)?;
                    let name = emitter.definitions.value("slot", ty);
                    parameters.push(name);
                    *term = name.to_string();
                }
            }
            entries.insert(
                paths,
                PendingContinuation {
                    name,
                    parameters,
                    store,
                    value,
                },
            );
            name
        };
        let args = if arguments.is_empty() {
            "()".into()
        } else {
            arguments.join(" ")
        };
        Ok(format!("{name} {args}"))
    }

    fn lower<'a, 'p>(
        &self,
        emitter: &mut Emitter<'a, 'p>,
        body: &Continuation<'_, 'a, 'p, Option<String>>,
    ) -> Result<()> {
        let mut entries = self.0.take();
        if entries.len() <= 1 {
            return entries.pop_first().map_or_else(
                || Ok(()),
                |(_, entry)| Self::lower_body(emitter, entry, body),
            );
        }

        // The checker only permits reads that are initialized on every path.
        // Keep the common part and adapt incoming slot layouts at the join.
        let shared = Self::default();
        let stores = entries
            .values()
            .map(|entry| &entry.store)
            .collect::<Vec<_>>();
        let projections = emitter.common_paths(&stores)?;
        for entry in entries.into_values() {
            let mut store = Store::new();
            for (&id, (ty, paths)) in &projections {
                let mut slots = BTreeMap::new();
                for path in paths {
                    slots.insert(path.clone(), emitter.read_path(&entry.store[&id], path)?);
                }
                store.insert(id, Local { ty: *ty, slots });
            }
            let value = entry.value.map(|(ty, name)| (ty, name.to_string()));
            let call = shared.call_typed(
                emitter,
                store,
                value.as_ref().map(|(ty, name)| (ty.clone(), name.as_str())),
            )?;
            emitter
                .definitions
                .define(entry.name, entry.parameters, call);
        }
        let (_, entry) = shared
            .0
            .into_inner()
            .pop_first()
            .expect("shared continuation");
        Self::lower_body(emitter, entry, body)
    }

    fn lower_body<'a, 'p>(
        emitter: &mut Emitter<'a, 'p>,
        entry: PendingContinuation,
        body: &Continuation<'_, 'a, 'p, Option<String>>,
    ) -> Result<()> {
        let term = body(
            emitter,
            entry.store,
            entry.value.map(|(_, name)| name.to_string()),
        )?;
        emitter
            .definitions
            .define(entry.name, entry.parameters, term);
        Ok(())
    }
}

type CommonPaths = BTreeMap<usize, (Type, Vec<Vec<usize>>)>;

impl<'a, 'p> Emitter<'a, 'p> {
    fn common_paths(&self, stores: &[&Store]) -> Result<CommonPaths> {
        let mut paths = CommonPaths::new();
        for (&id, local) in stores[0] {
            let locals = stores
                .iter()
                .map(|store| {
                    store
                        .get(&id)
                        .ok_or_else(|| self.error("unresolved live binding at join"))
                })
                .collect::<Result<Vec<_>>>()?;
            let mut ready = Vec::new();
            self.common_fields(&locals, local.ty, &mut Vec::new(), &mut ready);
            paths.insert(id, (local.ty, ready));
        }
        Ok(paths)
    }

    fn common_fields(
        &self,
        locals: &[&Local],
        ty: Type,
        path: &mut Vec<usize>,
        ready: &mut Vec<Vec<usize>>,
    ) {
        if locals.iter().any(|local| {
            !local
                .slots
                .keys()
                .any(|slot| path.starts_with(slot) || slot.starts_with(path))
        }) {
            return;
        }
        if locals.iter().all(|local| self.ready(local, ty, path)) {
            ready.push(path.clone());
        } else if let Some(fields) = self.closure.fields(ty) {
            for (field, ty) in fields.into_iter().enumerate() {
                path.push(field);
                self.common_fields(locals, ty, path, ready);
                path.pop();
            }
        }
    }

    fn ready(&self, local: &Local, ty: Type, path: &mut Vec<usize>) -> bool {
        if local.slots.keys().any(|slot| path.starts_with(slot)) {
            return true;
        }
        self.closure.fields(ty).is_some_and(|fields| {
            !fields.is_empty()
                && fields.into_iter().enumerate().all(|(field, ty)| {
                    path.push(field);
                    let ready = self.ready(local, ty, path);
                    path.pop();
                    ready
                })
        })
    }

    fn join(
        &mut self,
        ty: Type,
        next: &Continuation<'_, 'a, 'p>,
        branches: &dyn Fn(&mut Self, &Continuation<'_, 'a, 'p>) -> Result<String>,
    ) -> Result<String> {
        let point = Continuations::default();
        let body = branches(self, &|emitter, store, result| {
            point.call(emitter, store, Some((ty, &result)))
        })?;
        point.lower(self, &|emitter, store, result| {
            next(emitter, store, result.expect("branch result"))
        })?;
        Ok(body)
    }

    fn conditional(
        &mut self,
        condition: &Expression,
        yes: Block<'_>,
        no: Block<'_>,
        ty: Type,
        store: Store,
        next: &Continuation<'_, 'a, 'p>,
    ) -> Result<String> {
        self.expression(condition, store, &|emitter, store, value| {
            emitter.join(ty, next, &|emitter, merge| {
                let yes = emitter.block(yes.0, yes.1, store.clone(), merge)?;
                let no = emitter.block(no.0, no.1, store.clone(), merge)?;
                Ok(branch(&value, &yes, &no))
            })
        })
    }

    fn match_expression(
        &mut self,
        subject: &Expression,
        arms: &[Arm],
        ty: Type,
        store: Store,
        next: &Continuation<'_, 'a, 'p>,
    ) -> Result<String> {
        self.expression(subject, store, &|emitter, store, value| {
            emitter.join(ty, next, &|emitter, merge| {
                let Some(Shape::Enumeration { kind, variants }) = emitter.closure.shape(subject.ty)
                else {
                    let pattern = MatchValue {
                        ty: subject.ty,
                        value: &value,
                        variant: None,
                    };
                    return emitter.arms(arms, &pattern, store.clone(), merge);
                };
                let option = *kind == EnumerationKind::Option;
                let mut body = format!("match {value} with");
                for (tag, variant) in variants.iter().enumerate() {
                    let name = if option {
                        if tag == 0 {
                            "none".into()
                        } else {
                            "some".into()
                        }
                    } else {
                        format!("{}.variant_{tag}", emitter.ty(subject.ty))
                    };
                    let payload = variant.payload.map(|payload| {
                        let ty = emitter
                            .closure
                            .option_element(subject.ty)
                            .unwrap_or(payload);
                        emitter.value("payload", ty)
                    });
                    let reference = payload.map(|name| name.to_string());
                    let pattern = MatchValue {
                        ty: subject.ty,
                        value: &value,
                        variant: Some(VariantValue {
                            tag,
                            payload: reference.as_deref(),
                            option,
                        }),
                    };
                    let code = emitter.arms(arms, &pattern, store.clone(), merge)?;
                    let argument =
                        payload.map_or_else(String::new, |name| format!(" {}", name.binder()));
                    let _ = write!(body, "\n| {name}{argument} =>\n{}", indented(&code));
                }
                Ok(body)
            })
        })
    }

    fn arms(
        &mut self,
        arms: &[Arm],
        subject: &MatchValue<'_>,
        store: Store,
        next: &Continuation<'_, 'a, 'p>,
    ) -> Result<String> {
        let arms: Vec<_> = arms
            .iter()
            .filter(|arm| {
                arm.tag.is_none_or(|tag| {
                    subject
                        .variant
                        .as_ref()
                        .is_some_and(|value| value.tag == tag)
                })
            })
            .collect();
        let points: Vec<_> = arms.iter().map(|_| Continuations::default()).collect();
        let first = points
            .first()
            .ok_or_else(|| self.error("missing checked match fallback"))?;
        let entry = first.call(self, store, None)?;
        for (index, arm) in arms.iter().enumerate() {
            points[index].lower(self, &|emitter, store, _| {
                emitter.arm(arm, subject, store, next, &|emitter, store, ()| {
                    points
                        .get(index + 1)
                        .ok_or_else(|| emitter.error("missing checked match fallback"))?
                        .call(emitter, store, None)
                })
            })?;
        }
        Ok(entry)
    }

    fn arm(
        &mut self,
        arm: &Arm,
        subject: &MatchValue<'_>,
        store: Store,
        next: &Continuation<'_, 'a, 'p>,
        fallthrough: &Continuation<'_, 'a, 'p, ()>,
    ) -> Result<String> {
        let mut scoped = store.clone();
        for &(id, field, ty) in &arm.bindings {
            let variant = subject
                .variant
                .as_ref()
                .ok_or_else(|| self.error("unresolved match binding"))?;
            let payload = variant
                .payload
                .ok_or_else(|| self.error("missing match payload"))?;
            let term = if variant.option {
                payload.into()
            } else {
                project(payload, &[field])
            };
            scoped.insert(id, Local::ready(ty, self.allocate(id, term)));
        }
        let leave = |mut state: Store| {
            for &(id, ..) in &arm.bindings {
                state.remove(&id);
            }
            state
        };
        let matched = |emitter: &mut Self, state| {
            emitter.block(
                &arm.body,
                arm.tail.as_deref(),
                state,
                &|emitter, state, value| next(emitter, leave(state), value),
            )
        };
        let chosen = if let Some(guard) = &arm.guard {
            self.expression(guard, scoped, &|emitter, state, condition| {
                let yes = matched(emitter, state.clone())?;
                let no = fallthrough(emitter, leave(state), ())?;
                Ok(branch(&condition, &yes, &no))
            })?
        } else {
            matched(self, scoped)?
        };
        if let Some(literal) = &arm.literal {
            let condition = format!(
                "Zeo.Word.eq {} {}",
                subject.value,
                integer::literal(subject.ty, literal)
            );
            let no = fallthrough(self, store, ())?;
            Ok(branch(&condition, &chosen, &no))
        } else {
            Ok(chosen)
        }
    }

    fn path_type(&self, mut ty: Type, path: &[usize]) -> Result<Type> {
        for &field in path {
            ty = self
                .closure
                .fields(ty)
                .and_then(|fields| fields.get(field).copied())
                .ok_or_else(|| self.error("unresolved field in a local path"))?;
        }
        Ok(ty)
    }

    fn read(&self, store: &Store, id: usize, path: &[usize]) -> Result<String> {
        let local = store
            .get(&id)
            .ok_or_else(|| self.error("unresolved local binding"))?;
        let value = self.read_path(local, path)?;
        Ok(if self.borrowed_owner(id) {
            debug_assert!(path.is_empty());
            format!("({value}.contents)")
        } else {
            value
        })
    }

    fn read_path(&self, local: &Local, path: &[usize]) -> Result<String> {
        if let Some((prefix, term)) = local
            .slots
            .iter()
            .find(|(prefix, _)| path.starts_with(prefix))
        {
            return Ok(project(term, &path[prefix.len()..]));
        }
        let ty = self.path_type(local.ty, path)?;
        if let Some(fields) = self.closure.fields(ty)
            && !fields.is_empty()
        {
            let mut components = Vec::with_capacity(fields.len());
            for index in 0..fields.len() {
                let mut child = path.to_vec();
                child.push(index);
                components.push(self.read_path(local, &child)?);
            }
            return Ok(self.record(ty, &components));
        }
        Err(self.error("checked local read does not have an initialized value"))
    }

    fn write_place(
        &self,
        store: &mut Store,
        id: usize,
        path: &[usize],
        value: String,
    ) -> Result<()> {
        let local = store
            .get_mut(&id)
            .ok_or_else(|| self.error("unresolved local assignment"))?;
        if let Some((prefix, slot)) = local
            .slots
            .iter_mut()
            .find(|(prefix, _)| path.starts_with(prefix))
        {
            *slot = if self.borrowed_owner(id) {
                debug_assert!(path.is_empty());
                format!("(Zeo.Memory.Allocation.replace {slot} {value})")
            } else {
                update(slot, &path[prefix.len()..], value)
            };
        } else {
            local.slots.retain(|child, _| !child.starts_with(path));
            local.slots.insert(path.to_vec(), self.allocate(id, value));
        }
        Ok(())
    }

    fn constructor_operands(
        &mut self,
        fields: &[(usize, Expression)],
        store: Store,
        next: &Continuation<'_, 'a, 'p, Vec<String>>,
    ) -> Result<String> {
        self.operand_sequence(
            fields.iter().map(|(_, value)| value),
            Vec::new(),
            store,
            &|emitter, store, values| {
                // Evaluate in IR order, then arrange the resulting values in declaration order.
                let mut ordered = vec![String::new(); values.len()];
                for ((field, _), value) in fields.iter().zip(values) {
                    ordered[*field] = value;
                }
                next(emitter, store, ordered)
            },
        )
    }

    fn record(&self, ty: Type, fields: &[String]) -> String {
        format!("({}.mk {})", self.ty(ty), fields.join(" "))
    }

    fn variant(
        &mut self,
        ty: Type,
        tag: usize,
        payload: Option<&Expression>,
        store: Store,
        next: &Continuation<'_, 'a, 'p>,
    ) -> Result<String> {
        let option = self.closure.option_element(ty).is_some();
        let name = if option {
            if tag == 0 {
                "none".into()
            } else {
                "some".into()
            }
        } else {
            format!("{}.variant_{tag}", self.ty(ty))
        };
        if let Some(Expression {
            ty: payload_ty,
            kind: E::Aggregate(fields),
            ..
        }) = payload
        {
            self.constructor_operands(fields, store, &|emitter, store, values| {
                let payload = if option {
                    values[0].clone()
                } else {
                    emitter.record(*payload_ty, &values)
                };
                emitter.pure(ty, &format!("{name} {payload}"), store, next)
            })
        } else {
            self.pure(ty, &name, store, next)
        }
    }
}

struct MatchValue<'a> {
    ty: Type,
    value: &'a str,
    variant: Option<VariantValue<'a>>,
}

struct VariantValue<'a> {
    tag: usize,
    payload: Option<&'a str>,
    option: bool,
}

fn update(base: &str, path: &[usize], value: String) -> String {
    let Some((&field, rest)) = path.split_first() else {
        return value;
    };
    let child = update(&project(base, &[field]), rest, value);
    format!("({{ {base} with field_{field} := {child} }})")
}

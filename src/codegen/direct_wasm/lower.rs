mod atomic;
mod buffer;
mod control;
mod frame;
mod scalar;
mod text;
mod vector_alloc;
mod vector_ops;
use super::{Literals, index, layout};
use crate::aggregate::Types;
use crate::check::{Expression, ExpressionKind as E, Function, Statement as S, Type};
use crate::memory::Operation as Mem;
use crate::memory::objects::{Operation as ObjectOp, VectorOperation as VectorOp};
use std::collections::BTreeMap;
use wasm_encoder::{BlockType::Empty, Instruction as I, MemArg, ValType};
pub(super) mod memory;
pub(super) use memory::pointer;

pub(super) struct Body {
    pub locals: Vec<ValType>,
    pub instructions: Vec<I<'static>>,
    /// Packed slice constants whose address must be resolved in a linked object.
    pub literal_slices: BTreeMap<usize, (u32, u32)>,
}

struct Lowerer<'a> {
    types: &'a Types,
    literals: &'a mut Literals,
    checks: bool,
    parameters: u32,
    bindings: BTreeMap<usize, u32>,
    slot_types: BTreeMap<u32, Type>,
    frame: frame::Frame,
    sret: bool,
    depth: u32,
    loops: Vec<(usize, u32, u32)>,
    body: Body,
}

impl Body {
    pub fn lower(
        f: &Function,
        types: &Types,
        literals: &mut Literals,
        checks: bool,
    ) -> Result<Self, String> {
        let sret = memory::by_address(types, f.result);
        let mut lower = Lowerer {
            sret,
            depth: 0,
            loops: vec![],
            frame: frame::Frame::default(),
            slot_types: BTreeMap::new(),
            types,
            literals,
            checks,
            parameters: index(f.parameters.len() + usize::from(sret))?,
            bindings: BTreeMap::new(),
            body: Self {
                locals: vec![],
                instructions: vec![],
                literal_slices: BTreeMap::new(),
            },
        };
        for (i, (id, ty)) in f.parameters.iter().enumerate() {
            let slot = index(i + usize::from(sret))?;
            lower.bindings.insert(*id, slot);
            lower.slot_types.insert(slot, *ty);
            if f.boundary == Some(crate::syntax::Boundary::Export)
                && let Type::Integer(ty) = ty
                && ty.bits < 32
            {
                lower.push(I::LocalGet(slot));
                lower.normalize(*ty);
                lower.push(I::LocalSet(slot));
            }
        }
        lower.statements(&f.body)?;
        if f.result != Type::Void {
            lower.push(I::Unreachable);
        }
        lower.push(I::End);
        lower.finish_frame()?;
        Ok(lower.body)
    }
}

impl Lowerer<'_> {
    fn push(&mut self, i: I<'static>) {
        match i {
            I::If(_) | I::Block(_) | I::Loop(_) => self.depth += 1,
            I::End => self.depth = self.depth.saturating_sub(1),
            _ => {}
        }
        self.body.instructions.push(i);
    }

    fn temp(&mut self, ty: ValType) -> Result<u32, String> {
        let id = self
            .parameters
            .checked_add(index(self.body.locals.len())?)
            .ok_or("too many Wasm locals")?;
        self.body.locals.push(ty);
        Ok(id)
    }

    fn bind(&mut self, id: usize, ty: Type) -> Result<u32, String> {
        let repr = layout(self.types, ty)?.ok_or("direct-wasm cannot store a void local")?;
        let slot = self.temp(repr)?;
        self.bindings.insert(id, slot);
        self.slot_types.insert(slot, ty);
        Ok(slot)
    }

    fn slot(&self, id: usize) -> Result<u32, String> {
        self.bindings
            .get(&id)
            .copied()
            .ok_or_else(|| "direct-wasm expected an initialized local".into())
    }

    fn statements(&mut self, stmts: &[S]) -> Result<(), String> {
        for stmt in stmts {
            match stmt {
                S::Block(stmts) => self.statements(stmts)?,
                S::Return {
                    value,
                    cleanup,
                    tail: false,
                } => {
                    if self.sret {
                        self.push(I::LocalGet(0));
                    }
                    if let Some(expr) = value {
                        self.expr(expr)?;
                        if self.sret {
                            self.store_value(expr.ty)?;
                        }
                    }
                    if !(cleanup.normal.is_empty() && cleanup.error.is_empty()) {
                        let ty = value.as_ref().map_or(Type::Void, |expr| expr.ty);
                        let option = self.types.option_parts(ty).is_some();
                        if option || self.types.result_parts(ty).is_some() {
                            let result = if self.sret {
                                self.push(I::LocalGet(0));
                                self.push(I::I32Load(memory::memarg(0)));
                                None
                            } else {
                                let result = self.temp(ValType::I64)?;
                                self.push(I::LocalTee(result));
                                self.high_word();
                                Some(result)
                            };
                            if option {
                                self.push(I::I32Eqz);
                            }
                            self.push(I::If(Empty));
                            self.statements(&cleanup.error)?;
                            self.push(I::Else);
                            self.statements(&cleanup.normal)?;
                            self.push(I::End);
                            if let Some(result) = result {
                                self.push(I::LocalGet(result));
                            }
                        } else {
                            self.statements(&cleanup.normal)?;
                        }
                    }
                    self.push(I::Return);
                }
                S::Expression(expr) => {
                    self.expr(expr)?;
                    if expr.ty != Type::Void {
                        self.push(I::Drop);
                    }
                }
                S::Break(id) | S::Continue(id) => {
                    let (_, exit, next) = self
                        .loops
                        .iter()
                        .rev()
                        .find(|(label, _, _)| id.is_none_or(|x| x == *label))
                        .ok_or("missing direct-wasm loop target")?;
                    self.push(I::Br(
                        self.depth
                            - if matches!(stmt, S::Break(_)) {
                                exit
                            } else {
                                next
                            },
                    ));
                }
                S::For {
                    id,
                    var,
                    start,
                    end,
                    inclusive,
                    body,
                    ..
                } => self.for_loop(*id, *var, start, end, *inclusive, body)?,
                S::Uninitialized(id, ty) => {
                    self.initialize(*id, *ty, None)?;
                }
                S::Local(id, value) => {
                    self.initialize(*id, value.ty, Some(value))?;
                }
                S::If(test, yes, no) => {
                    self.expr(test)?;
                    self.push(I::If(Empty));
                    self.statements(yes)?;
                    if !no.is_empty() {
                        self.push(I::Else);
                        self.statements(no)?;
                    }
                    self.push(I::End);
                }
                S::While {
                    id,
                    condition,
                    body,
                    ..
                } => {
                    self.push(I::Block(Empty));
                    self.push(I::Loop(Empty));
                    self.expr(condition)?;
                    self.push(I::I32Eqz);
                    self.push(I::BrIf(1));
                    self.loops.push((*id, self.depth - 1, self.depth));
                    self.statements(body)?;
                    self.loops.pop();
                    self.push(I::Br(0));
                    self.push(I::End);
                    self.push(I::End);
                }
                S::Match { value, arms, dispatch: true } => self.dispatch_match(value, arms)?,
                S::Match {
                    value,
                    arms,
                    dispatch: false,
                } => {
                    self.match_value(value, arms, Type::Void, false)?;
                }
                _ => return Err("direct-wasm does not support this statement or cleanup".into()),
            }
        }
        Ok(())
    }

    fn high_word(&mut self) {
        self.push(I::I64Const(32));
        self.push(I::I64ShrU);
        self.push(I::I32WrapI64);
    }

    fn trap_if(&mut self) {
        self.push(I::If(Empty));
        self.push(I::Unreachable);
        self.push(I::End);
    }

    fn expr(&mut self, expr: &Expression) -> Result<(), String> {
        layout(self.types, expr.ty)?;
        match &expr.kind {
            E::Local(id) => self.push(I::LocalGet(self.slot(*id)?)),
            E::Integer(n) => self.integer_literal(expr.ty, n)?,
            E::Float(bits) => self.float_literal(expr.ty, *bits)?,
            E::Bool(b) => self.push(I::I32Const(i32::from(*b))),
            E::Call(id, args) => {
                self.call(*id, args, expr.ty)?;
                if let Type::Integer(ty) = expr.ty {
                    self.normalize(ty);
                }
            }
            E::Aggregate(fields) => self.aggregate(expr.ty, fields)?,
            E::Repeat(value, length) => self.repeat(expr.ty, value, *length)?,
            E::BorrowTemp(value) => {
                let offset = self.reserve(value.ty)?;
                self.frame_address(offset)?;
                self.expr(value)?;
                self.store_value(value.ty)?;
                self.frame_address(offset)?;
            }
            E::Reference(inner, _) => self.expr(inner)?,
            E::Borrow(inner) => self.address(inner)?,
            E::Field(..) | E::Deref(_) | E::RawPtrIndex(..) | E::Index(..) => {
                self.address(expr)?;
                self.load_value(expr.ty)?;
            }
            E::String(bytes) => {
                let offset = self.literals.offset(bytes)?;
                let length = index(bytes.len())?;
                self.body
                    .literal_slices
                    .insert(self.body.instructions.len(), (offset, length));
                // The encoder selects the final address once it knows the stack and data layout.
                self.push(I::I64Const(0));
            }
            E::Assign(place, value) => {
                if let E::Local(id) = place.kind
                    && !memory::by_address(self.types, place.ty)
                {
                    self.expr(value)?;
                    self.push(I::LocalSet(self.slot(id)?));
                } else {
                    let value_slot = self.snapshot(value)?;
                    self.address(place)?;
                    self.push(I::LocalGet(value_slot));
                    self.store_value(place.ty)?;
                }
            }
            E::Binary(op, left, right) => {
                self.expr(left)?;
                self.scalar_binary_value(op, left.ty, right)?;
            }
            E::CompoundAssign(op, place, rhs) => {
                let repr = layout(self.types, rhs.ty)?.ok_or("void in direct-wasm assignment")?;
                let value = self.save(rhs, repr)?;
                if let E::Local(id) = place.kind {
                    self.push(I::LocalGet(self.slot(id)?));
                    self.compound_scalar_value(op, place.ty, rhs.ty, value)?;
                    self.push(I::LocalSet(self.slot(id)?));
                } else {
                    self.address(place)?;
                    let dest = self.temp(ValType::I32)?;
                    self.push(I::LocalTee(dest));
                    self.push(I::LocalGet(dest));
                    self.load_value(place.ty)?;
                    self.compound_scalar_value(op, place.ty, rhs.ty, value)?;
                    self.store_value(place.ty)?;
                }
            }
            E::Not(value) => {
                self.expr(value)?;
                self.push(I::I32Eqz);
            }
            E::Unary(op, value) => self.unary_scalar(op, value)?,
            E::Numeric(op, args) => self.numeric_scalar(op, args, expr.ty)?,
            E::Convert(mode, target, value) => self.convert_scalar(*mode, target.ty(), expr.ty, value)?,
            E::ConvertedLiteral(mode, value, error) if mode.checked() => {
                let slot = self.snapshot(value)?;
                self.numeric_option(expr.ty, slot, None, *error)?;
            }
            E::ConvertedLiteral(mode, value, error) => {
                if *error && *mode == crate::arithmetic::convert::Mode::Assert {
                    self.push(I::Unreachable);
                }
                self.expr(value)?;
            }
            E::Memory(Mem::Length, args) => {
                self.expr(&args[0])?;
                self.high_word();
            }
            E::Memory(Mem::Subslice, args) => self.subslice(args)?,
            E::Interior(op, args) => self.interior(*op, args, expr.ty)?,
            E::Memory(Mem::Object(ObjectOp::Storage), _) => {
                let offset = self.zeroed_frame_value(expr.ty)?;
                self.frame_address(offset)?;
            }
            E::Memory(Mem::Text(crate::text::Operation::Bytes), args) => self.expr(&args[0])?,
            E::Memory(Mem::Text(crate::text::Operation::Length), args) => {
                self.expr(&args[0])?;
                self.high_word();
            }
            E::Memory(Mem::Text(crate::text::Operation::Validate(len)), args) => {
                self.validate_text(&args[0], *len, expr.ty)?;
            }
            E::Memory(Mem::Vector(op), args) => match *op {
                VectorOp::Fixed(capacity) => self.vector_fixed(capacity, args, expr.ty)?,
                VectorOp::Heap(element) => self.vector_heap(element, args, expr.ty)?,
                VectorOp::Grow => self.vector_grow(args, expr.ty)?,
                VectorOp::End => self.vector_end(&args[0])?,
                other => self.vector_contents(other, args, expr.ty)?,
            },
            E::Memory(op, args) => self.pointer_op(*op, args, expr.ty)?,
            E::SliceIndex(slice, offset) => {
                let base = self.save(slice, ValType::I64)?;
                let offset = self.save(offset, ValType::I32)?;
                if self.checks {
                    self.push(I::LocalGet(offset));
                    self.push(I::LocalGet(base));
                    self.high_word();
                    self.push(I::I32GeU);
                    self.trap_if();
                }
                self.push(I::LocalGet(base));
                self.push(I::I32WrapI64);
                self.push(I::LocalGet(offset));
                self.push(I::I32Add);
                self.push(I::I32Load8U(MemArg {
                    offset: 0,
                    align: 0,
                    memory_index: 0,
                }));
            }
            E::Variant(tag, payload) => {
                self.variant(expr.ty, *tag, payload.as_deref())?;
            }
            E::If {
                condition,
                yes,
                no,
                diverges,
            } => {
                self.conditional(condition, yes, no, expr.ty, *diverges)?;
            }
            E::Match {
                value,
                arms,
                diverges,
            } => {
                self.match_value(value, arms, expr.ty, *diverges)?;
            }
            E::Try(value, result, cleanup, _) => {
                self.try_value(value, *result, expr.ty, cleanup)?;
            }
            E::Discard(value) => {
                self.expr(value)?;
                if value.ty != Type::Void {
                    self.push(I::Drop);
                }
            }
            E::Void => {}
            _ => return Err("direct-wasm does not support this expression".into()),
        }
        Ok(())
    }

    // Save the value before a guard or destination expression can mutate its source.
    fn snapshot(&mut self, value: &Expression) -> Result<u32, String> {
        if !memory::by_address(self.types, value.ty) {
            return self.save(
                value,
                layout(self.types, value.ty)?.ok_or("expected non-void value")?,
            );
        }
        let offset = self.reserve(value.ty)?;
        self.frame_address(offset)?;
        self.expr(value)?;
        self.store_value(value.ty)?;
        let slot = self.temp(ValType::I32)?;
        self.frame_address(offset)?;
        self.push(I::LocalSet(slot));
        Ok(slot)
    }

    fn save(&mut self, value: &Expression, ty: ValType) -> Result<u32, String> {
        self.expr(value)?;
        let id = self.temp(ty)?;
        self.push(I::LocalSet(id));
        Ok(id)
    }

    // Subslice bounds are explicit language checks in every build profile.
    fn subslice(&mut self, args: &[Expression]) -> Result<(), String> {
        let base = self.save(&args[0], ValType::I64)?;
        let start = self.save(&args[1], ValType::I32)?;
        let len = self.save(&args[2], ValType::I32)?;
        self.push(I::LocalGet(start));
        self.push(I::LocalGet(base));
        self.high_word();
        self.push(I::I32GtU);
        self.trap_if();
        self.push(I::LocalGet(len));
        self.push(I::LocalGet(base));
        self.high_word();
        self.push(I::LocalGet(start));
        self.push(I::I32Sub);
        self.push(I::I32GtU);
        self.trap_if();
        self.push(I::LocalGet(base));
        self.push(I::I32WrapI64);
        self.push(I::LocalGet(start));
        self.push(I::I32Add);
        self.push(I::I64ExtendI32U);
        self.push(I::LocalGet(len));
        self.push(I::I64ExtendI32U);
        self.push(I::I64Const(32));
        self.push(I::I64Shl);
        self.push(I::I64Or);
        Ok(())
    }
}

mod atomic;
mod buffer;
mod control;
mod frame;
mod inline;
mod scalar;
mod sync;
mod text;
mod vector_alloc;
mod vector_ops;
mod visit;
use super::{Arch, Literals, RelocRef, index, layout};
use crate::aggregate::Types;
use crate::check::{Expression, ExpressionKind as E, Function, ReturnMode, Statement as S, Type};
use crate::memory::Operation as Mem;
use crate::memory::objects::{Operation as ObjectOp, VectorOperation as VectorOp};
use std::collections::BTreeMap;
use wasm_encoder::{BlockType::Empty, Instruction as I, MemArg, ValType};
pub(super) mod memory;
pub(super) use inline::Inlining;
pub(super) use memory::pointer;

pub(super) struct Body {
    pub locals: Vec<ValType>,
    pub instructions: Vec<I<'static>>,
    pub relocs: BTreeMap<usize, RelocRef>,
}

struct Lowerer<'a> {
    arch: Arch,
    types: &'a Types,
    functions: &'a [Function],
    function: usize,
    inlining: &'a Inlining,
    literals: &'a mut Literals,
    checks: bool,
    emit_atomics: bool,
    parameters: u32,
    bindings: BTreeMap<usize, u32>,
    scalar_references: BTreeMap<usize, u32>,
    constants: BTreeMap<usize, Expression>,
    slot_types: BTreeMap<u32, Type>,
    frame: frame::Frame,
    sret: Option<u32>,
    inline_exit: Option<u32>,
    inline_depth: usize,
    inline_budget: usize,
    depth: u32,
    loops: Vec<(usize, u32, u32)>,
    body: Body,
}

impl Body {
    pub fn with_locals(locals: Vec<ValType>) -> Self {
        Self {
            locals,
            instructions: Vec::new(),
            relocs: BTreeMap::new(),
        }
    }

    pub fn lower(
        id: usize,
        program: &super::Program,
        inlining: &Inlining,
        arch: Arch,
        literals: &mut Literals,
        checks: bool,
        emit_atomics: bool,
    ) -> Result<Self, String> {
        let types = &program.types;
        let f = &program.functions[id];
        let sret = memory::by_address(arch, types, f.result);
        let mut lower = Lowerer {
            arch,
            functions: &program.functions,
            function: id,
            inlining,
            sret: sret.then_some(0),
            inline_exit: None,
            inline_depth: 0,
            inline_budget: inlining.budget(id),
            depth: 0,
            loops: vec![],
            frame: frame::Frame::default(),
            slot_types: BTreeMap::new(),
            types,
            literals,
            checks,
            emit_atomics,
            parameters: index(f.parameters.len() + usize::from(sret))?,
            bindings: BTreeMap::new(),
            scalar_references: BTreeMap::new(),
            constants: BTreeMap::new(),
            body: Self::with_locals(Vec::new()),
        };
        for (i, (id, ty)) in f.parameters.iter().enumerate() {
            let slot = index(i + usize::from(sret))?;
            lower.bindings.insert(*id, slot);
            lower.slot_types.insert(slot, *ty);
            if f.boundary == Some(crate::syntax::Boundary::Export) {
                match ty {
                    Type::Bool => {
                        lower.push(I::LocalGet(slot));
                        lower.normalize_bool();
                        lower.push(I::LocalSet(slot));
                    }
                    Type::Integer(ty) if ty.bits < 32 => {
                        lower.push(I::LocalGet(slot));
                        lower.normalize(*ty);
                        lower.push(I::LocalSet(slot));
                    }
                    _ => {}
                }
            }
        }
        lower.statements(&f.body)?;
        if f.result != Type::Void {
            lower.push(I::Unreachable);
        }
        lower.push(I::End);
        lower.optimize();
        lower.finish_frame()?;
        super::optimize::compact_locals(&mut lower.body, lower.parameters);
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
        let repr =
            layout(self.arch, self.types, ty)?.ok_or("direct-wasm cannot store a void local")?;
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
        for stmt in S::reachable_prefix(stmts) {
            match stmt {
                S::Block(stmts) | S::Unsafe(stmts) => self.statements(stmts)?,
                S::VerificationBarrier(..) => {}
                S::Return {
                    value,
                    cleanup,
                    mode: ReturnMode::Ordinary,
                } => {
                    if let Some(sret) = self.sret {
                        self.push(I::LocalGet(sret));
                    }
                    if let Some(expr) = value {
                        self.expr(expr)?;
                        if self.sret.is_some() {
                            self.store_value(expr.ty)?;
                        }
                    }
                    if !(cleanup.normal.is_empty() && cleanup.error.is_empty()) {
                        let ty = value.as_ref().map_or(Type::Void, |expr| expr.ty);
                        let option = self.types.option_parts(ty).is_some();
                        if option || self.types.result_parts(ty).is_some() {
                            let result = if let Some(sret) = self.sret {
                                self.push(I::LocalGet(sret));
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
                    self.return_to_caller();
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
                    let constant = if self.inlining.modified(self.function, *id) {
                        None
                    } else {
                        self.evaluated_integer(value)
                    };
                    self.initialize(*id, value.ty, Some(constant.as_ref().unwrap_or(value)))?;
                    if let Some(constant) = constant {
                        self.constants.insert(*id, constant);
                    }
                }
                S::If(test, yes, no) => {
                    self.expr(test)?;
                    self.push(I::If(Empty));
                    self.statements(yes)?;
                    if !S::runtime_is_empty(no) {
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
                    if !matches!(condition.kind, E::Bool(true)) {
                        self.expr(condition)?;
                        self.push(I::I32Eqz);
                        self.push(I::BrIf(1));
                    }
                    self.loops.push((*id, self.depth - 1, self.depth));
                    self.statements(body)?;
                    self.loops.pop();
                    self.push(I::Br(0));
                    self.push(I::End);
                    self.push(I::End);
                }
                S::Match {
                    value,
                    arms,
                    dispatch: true,
                    diverges,
                } => self.dispatch_match(value, arms, *diverges)?,
                S::Match {
                    value,
                    arms,
                    dispatch: false,
                    diverges,
                } => {
                    self.match_value(value, arms, Type::Void, *diverges)?;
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

    fn integer_constant<'a>(&'a self, expr: &'a Expression) -> Option<&'a str> {
        let expr = match expr.kind {
            E::Local(id) => self.constants.get(&id)?,
            _ => expr,
        };
        if let E::Integer(literal) = &expr.kind {
            Some(literal)
        } else {
            None
        }
    }

    fn expr(&mut self, expr: &Expression) -> Result<(), String> {
        if let Some(operands) = expr.diverging_call_prefix() {
            for operand in operands {
                self.expr(operand)?;
                if operand.ty != Type::Void && !operand.diverges() {
                    self.push(I::Drop);
                }
            }
            return Ok(());
        }
        layout(self.arch, self.types, expr.ty)?;
        match &expr.kind {
            E::PointerSentinel(address) => self.push(self.arch.ptr_const(*address)),
            E::FunctionPointer(id) => {
                self.relocate(RelocRef::FuncPtr(*id), self.arch.ptr_const(0u32));
            }
            E::CallbackCall { callee, arguments } => self.callback(callee, arguments, expr.ty)?,
            E::Local(id) => match self.constants.get(id) {
                Some(Expression {
                    kind: E::Integer(literal),
                    ..
                }) => {
                    let literal = literal.clone();
                    self.integer_literal(expr.ty, &literal)?;
                }
                Some(Expression {
                    kind: E::Bool(value),
                    ..
                }) => self.push(I::I32Const(i32::from(*value))),
                _ => self.push(I::LocalGet(self.slot(*id)?)),
            },
            E::Integer(n) => self.integer_literal(expr.ty, n)?,
            E::Float(bits) => self.float_literal(expr.ty, *bits)?,
            E::Bool(b) => self.push(I::I32Const(i32::from(*b))),
            E::Call(id, args) => {
                self.call(*id, args, expr.ty)?;
                if self.functions[*id].boundary == Some(crate::syntax::Boundary::Import) {
                    match expr.ty {
                        Type::Integer(ty) => self.normalize(ty),
                        Type::Bool => self.normalize_bool(),
                        _ => {}
                    }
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
            E::SliceIndex(..)
            | E::Static(_)
            | E::Field(..)
            | E::Deref(_)
            | E::RawPtrIndex(..)
            | E::Index(..) => {
                if let Some(slot) = self.direct_local(expr)? {
                    self.push(I::LocalGet(slot));
                } else {
                    self.read_place(expr)?;
                }
            }
            E::String(bytes) => {
                self.literal_slice(bytes, expr.ty)?;
            }
            E::Assign(place, value) => {
                if let Some(slot) = self.direct_local(place)? {
                    self.expr(value)?;
                    self.push(I::LocalSet(slot));
                } else {
                    let value_slot = self.snapshot(value)?;
                    let access = self.place_access(place)?;
                    self.push(I::LocalGet(value_slot));
                    self.store_at(place.ty, access)?;
                }
            }
            E::Binary(op, left, right) => {
                self.expr(left)?;
                self.scalar_binary_value(op, left.ty, right)?;
            }
            E::CompoundAssign(op, place, rhs) => {
                let constant =
                    if op == "*" && matches!(place.ty, Type::Integer(ty) if ty.bits == 64) {
                        self.evaluated_integer(rhs)
                    } else {
                        None
                    };
                let rhs = constant.as_ref().unwrap_or(rhs);
                let repr = layout(self.arch, self.types, rhs.ty)?
                    .ok_or("void in direct-wasm assignment")?;
                let value = self.save(rhs, repr)?;
                if let Some(slot) = self.direct_local(place)? {
                    self.push(I::LocalGet(slot));
                    self.compound_scalar_value(op, place.ty, rhs, value)?;
                    self.push(I::LocalSet(slot));
                } else {
                    let access = self.place_access(place)?;
                    let dest = self.temp(self.arch.ptr_val_type())?;
                    self.push(I::LocalTee(dest));
                    self.push(I::LocalGet(dest));
                    self.load_at(place.ty, access)?;
                    self.compound_scalar_value(op, place.ty, rhs, value)?;
                    self.store_at(place.ty, access)?;
                }
            }
            E::Not(value) => {
                self.expr(value)?;
                self.push(I::I32Eqz);
            }
            E::Unary(op, value) => self.unary_scalar(op, value)?,
            E::Numeric(op, args) => self.numeric_scalar(op, args, expr.ty)?,
            E::Convert(mode, target, value) => {
                self.convert_scalar(*mode, target.ty(), expr.ty, value)?;
            }
            E::ConvertedLiteral(mode, value, error, _) if mode.checked() => {
                let slot = self.snapshot(value)?;
                self.numeric_option(expr.ty, slot, None, *error)?;
            }
            E::ConvertedLiteral(mode, value, error, _) => {
                if *error && *mode == crate::arithmetic::convert::Mode::Assert {
                    self.push(I::Unreachable);
                }
                self.expr(value)?;
            }
            E::Interior(op, args) => self.interior(*op, args, expr.ty)?,
            E::Sync(op, args) => self.sync(*op, args, expr.ty)?,
            E::Memory(Mem::Length | Mem::Text(crate::text::Operation::Length), args) => {
                self.expr(&args[0])?;
                self.slice_length();
            }
            E::Memory(Mem::Subslice, args) => self.subslice(args, expr.ty)?,
            E::Memory(Mem::Object(ObjectOp::Storage), _) => {
                let offset = self.zeroed_frame_value(expr.ty)?;
                self.frame_address(offset)?;
            }
            E::Memory(Mem::Text(crate::text::Operation::Bytes), args) => self.expr(&args[0])?,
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
            E::Variant(tag, payload) => {
                self.variant(expr.ty, *tag, payload.as_deref())?;
            }
            E::If {
                condition,
                yes,
                no,
                diverges,
                ..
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
                if value.ty != Type::Void && !value.diverges() {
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
        if !memory::by_address(self.arch, self.types, value.ty) {
            return self.save(
                value,
                layout(self.arch, self.types, value.ty)?.ok_or("expected non-void value")?,
            );
        }
        let offset = self.reserve(value.ty)?;
        self.frame_address(offset)?;
        self.expr(value)?;
        self.store_value(value.ty)?;
        let slot = self.temp(self.arch.ptr_val_type())?;
        self.frame_address(offset)?;
        self.push(I::LocalSet(slot));
        Ok(slot)
    }

    fn relocate(&mut self, reference: RelocRef, placeholder: I<'static>) {
        self.body
            .relocs
            .insert(self.body.instructions.len(), reference);
        self.push(placeholder);
    }

    fn normalize_bool(&mut self) {
        self.push(I::I32Const(0));
        self.push(I::I32Ne);
    }

    fn callback(
        &mut self,
        callee: &Expression,
        args: &[Expression],
        result: Type,
    ) -> Result<(), String> {
        let pointer = self.save(callee, self.arch.ptr_val_type())?;
        let mut arguments = Vec::with_capacity(args.len());
        for arg in args {
            arguments.push(self.snapshot(arg)?);
        }
        self.push(I::LocalGet(pointer));
        self.push(self.arch.ptr_eqz());
        self.trap_if();
        for arg in arguments {
            self.push(I::LocalGet(arg));
        }
        self.push(I::LocalGet(pointer));
        let Type::Aggregate(key) = callee.ty else {
            return Err("expected callback type".into());
        };
        self.relocate(
            RelocRef::Callback(key),
            I::CallIndirect {
                type_index: 0,
                table_index: 0,
            },
        );
        match result {
            Type::Bool => self.normalize_bool(),
            Type::Integer(ty) => self.normalize(ty),
            _ => {}
        }
        Ok(())
    }

    fn save(&mut self, value: &Expression, ty: ValType) -> Result<u32, String> {
        self.expr(value)?;
        let id = self.temp(ty)?;
        self.push(I::LocalSet(id));
        Ok(id)
    }
}

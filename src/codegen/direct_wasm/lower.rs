use super::{Literals, index, layout};
use crate::aggregate::Types;
use crate::check::{Arm, Expression, ExpressionKind as E, Function, Statement as S, Type};
use crate::memory::Operation as Mem;
use std::collections::BTreeMap;
use wasm_encoder::{BlockType::Empty, Instruction as I, MemArg, ValType};

pub(super) struct Body {
    pub locals: Vec<ValType>,
    pub instructions: Vec<I<'static>>,
}

struct Lowerer<'a> {
    types: &'a Types,
    literals: &'a mut Literals,
    checks: bool,
    parameters: u32,
    bindings: BTreeMap<usize, u32>,
    body: Body,
}

impl Body {
    pub fn lower(
        f: &Function,
        types: &Types,
        literals: &mut Literals,
        checks: bool,
    ) -> Result<Self, String> {
        let mut lower = Lowerer {
            types,
            literals,
            checks,
            parameters: index(f.parameters.len())?,
            bindings: BTreeMap::new(),
            body: Self {
                locals: vec![],
                instructions: vec![],
            },
        };
        for (i, (id, _)) in f.parameters.iter().enumerate() {
            lower.bindings.insert(*id, index(i)?);
        }
        lower.statements(&f.body)?;
        if f.result != Type::Void {
            lower.push(I::Unreachable);
        }
        lower.push(I::End);
        Ok(lower.body)
    }
}

impl Lowerer<'_> {
    fn push(&mut self, i: I<'static>) {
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
                } if cleanup.normal.is_empty() && cleanup.error.is_empty() => {
                    if let Some(expr) = value {
                        self.expr(expr)?;
                    }
                    self.push(I::Return);
                }
                S::Expression(expr) => {
                    self.expr(expr)?;
                    if expr.ty != Type::Void {
                        self.push(I::Drop);
                    }
                }
                S::Local(id, value) => {
                    self.expr(value)?;
                    let slot = self.bind(*id, value.ty)?;
                    self.push(I::LocalSet(slot));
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
                    condition, body, ..
                } => {
                    self.push(I::Block(Empty));
                    self.push(I::Loop(Empty));
                    self.expr(condition)?;
                    self.push(I::I32Eqz);
                    self.push(I::BrIf(1));
                    self.statements(body)?;
                    self.push(I::Br(0));
                    self.push(I::End);
                    self.push(I::End);
                }
                S::Match {
                    value,
                    arms,
                    dispatch: false,
                } if self.types.option_parts(value.ty).is_some() => {
                    self.option_match(value, arms)?;
                }
                _ => return Err("direct-wasm does not support this statement or cleanup".into()),
            }
        }
        Ok(())
    }

    // Option<usize> stores its tag in the high word and its payload in the low word.
    fn option_match(&mut self, value: &Expression, arms: &[Arm]) -> Result<(), String> {
        let [a, b] = arms else {
            return Err("direct-wasm requires both explicit Option arms".into());
        };
        let (some, none) = match (a.tag, b.tag) {
            (Some(1), Some(0)) => (a, b),
            (Some(0), Some(1)) => (b, a),
            _ => return Err("direct-wasm requires explicit Some and None arms".into()),
        };
        if arms.iter().any(|arm| {
            arm.guard.is_some()
                || arm.literal.is_some()
                || arm.tail.is_some()
                || !arm.cleanup.is_empty()
        }) {
            return Err(
                "direct-wasm does not support guarded or value-producing match arms".into(),
            );
        }
        let subject = self.temp(ValType::I64)?;
        self.expr(value)?;
        self.push(I::LocalTee(subject));
        self.high_word();
        self.push(I::If(Empty));
        for (id, field, ty) in &some.bindings {
            if *field != 0 {
                return Err("unsupported direct-wasm option payload".into());
            }
            let slot = self.bind(*id, *ty)?;
            self.push(I::LocalGet(subject));
            self.push(I::I32WrapI64);
            self.push(I::LocalSet(slot));
        }
        self.statements(&some.body)?;
        self.push(I::Else);
        self.statements(&none.body)?;
        self.push(I::End);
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
            E::Integer(n) => self.push(I::I32Const(
                n.parse::<i32>()
                    .or_else(|_| n.parse::<u32>().map(u32::cast_signed))
                    .map_err(|_| "unsupported wasm32 literal")?,
            )),
            E::Bool(b) => self.push(I::I32Const(i32::from(*b))),
            E::Call(id, args) => {
                for arg in args {
                    self.expr(arg)?;
                }
                self.push(I::Call(index(*id)?));
            }
            E::Reference(inner, _) => self.expr(inner)?,
            E::String(bytes) => {
                let addr = self.literals.address(bytes)?;
                let packed = (u64::from(index(bytes.len())?) << 32) | u64::from(addr);
                self.push(I::I64Const(packed.cast_signed()));
            }
            E::Assign(place, value) => {
                let E::Local(id) = place.kind else {
                    return Err("direct-wasm supports assignment only to locals".into());
                };
                self.expr(value)?;
                self.push(I::LocalSet(self.slot(id)?));
            }
            E::Binary(op, left, right) => {
                let Type::Integer(integer) = left.ty else {
                    return Err("direct-wasm requires integer comparison operands".into());
                };
                let i = match op.as_str() {
                    "==" => I::I32Eq,
                    "<" if integer.signed => I::I32LtS,
                    "<" => I::I32LtU,
                    _ => return Err(format!("direct-wasm does not support binary operator {op}")),
                };
                self.expr(left)?;
                self.expr(right)?;
                self.push(i);
            }
            E::Numeric(op, args)
                if op == "wrapping_add" && matches!(expr.ty, Type::Integer(i) if i.bits == 32) =>
            {
                for arg in args {
                    self.expr(arg)?;
                }
                self.push(I::I32Add);
            }
            E::Memory(Mem::Length, args) => {
                self.expr(&args[0])?;
                self.high_word();
            }
            E::Memory(Mem::Subslice, args) => self.subslice(args)?,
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
            E::Variant(tag, payload) if self.types.option_parts(expr.ty).is_some() => {
                match (tag, payload) {
                    (0, None) => self.push(I::I64Const(0)),
                    (1, Some(value)) => {
                        let E::Aggregate(fields) = &value.kind else {
                            return Err("unsupported direct-wasm option payload".into());
                        };
                        let [(0, inner)] = fields.as_slice() else {
                            return Err("unsupported direct-wasm option fields".into());
                        };
                        self.expr(inner)?;
                        self.push(I::I64ExtendI32U);
                        self.push(I::I64Const(1 << 32));
                        self.push(I::I64Or);
                    }
                    _ => return Err("invalid direct-wasm Option constructor".into()),
                }
            }
            E::Void => {}
            _ => return Err("direct-wasm does not support this expression".into()),
        }
        Ok(())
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

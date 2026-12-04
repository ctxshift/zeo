use crate::config::Platform;
use wasm_encoder::{ConstExpr, Instruction as I, MemArg, ValType};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Arch {
    Wasm32,
    Wasm64,
}

macro_rules! pointer_op {
    ($name:ident, $op32:ident, $op64:ident) => {
        pub fn $name(self) -> I<'static> {
            match self {
                Self::Wasm32 => I::$op32,
                Self::Wasm64 => I::$op64,
            }
        }
    };
}

impl Arch {
    pub fn for_platform(platform: Platform) -> Result<Self, String> {
        match platform {
            Platform::Wasm32Freestanding => Ok(Self::Wasm32),
            Platform::Wasm64Freestanding => Ok(Self::Wasm64),
            _ => Err("direct-wasm requires a freestanding Wasm target".into()),
        }
    }

    pub fn ptr_val_type(self) -> ValType {
        match self {
            Self::Wasm32 => ValType::I32,
            Self::Wasm64 => ValType::I64,
        }
    }

    pub fn ptr_bytes(self) -> u32 {
        u32::from(self.ptr_bits() / 8)
    }

    pub fn ptr_bits(self) -> u8 {
        match self {
            Self::Wasm32 => 32,
            Self::Wasm64 => 64,
        }
    }

    pub fn ptr_const(self, value: impl Into<u64>) -> I<'static> {
        let value = value.into();
        match self {
            Self::Wasm32 => {
                let [a, b, c, d, ..] = value.to_le_bytes();
                I::I32Const(i32::from_le_bytes([a, b, c, d]))
            }
            Self::Wasm64 => I::I64Const(value.cast_signed()),
        }
    }

    pub fn const_expr(self, value: u32) -> ConstExpr {
        match self {
            Self::Wasm32 => ConstExpr::i32_const(value.cast_signed()),
            Self::Wasm64 => ConstExpr::i64_const(i64::from(value)),
        }
    }

    pub fn ptr_load(self, arg: MemArg) -> I<'static> {
        match self {
            Self::Wasm32 => I::I32Load(arg),
            Self::Wasm64 => I::I64Load(arg),
        }
    }

    pub fn ptr_store(self, arg: MemArg) -> I<'static> {
        match self {
            Self::Wasm32 => I::I32Store(arg),
            Self::Wasm64 => I::I64Store(arg),
        }
    }

    pointer_op!(ptr_add, I32Add, I64Add);
    pointer_op!(ptr_sub, I32Sub, I64Sub);
    pointer_op!(ptr_mul, I32Mul, I64Mul);
    pointer_op!(ptr_eqz, I32Eqz, I64Eqz);
    pointer_op!(ptr_eq, I32Eq, I64Eq);
    pointer_op!(ptr_ne, I32Ne, I64Ne);
    pointer_op!(ptr_lt_u, I32LtU, I64LtU);
    pointer_op!(ptr_ge_u, I32GeU, I64GeU);
    pointer_op!(ptr_gt_u, I32GtU, I64GtU);
    pointer_op!(ptr_and, I32And, I64And);
    pointer_op!(ptr_shl, I32Shl, I64Shl);
    pointer_op!(ptr_shr_u, I32ShrU, I64ShrU);
}

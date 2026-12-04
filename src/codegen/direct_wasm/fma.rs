//! Exact fused multiply-add for binary32 and binary64, using the same
//! least-subnormal-squared accumulator as the freestanding C runtime.
use super::{Arch, Body, FMA_BITS};
use wasm_encoder::{BlockType, Instruction as I, MemArg, ValType};

pub(super) fn bits_signature(arch: Arch) -> Vec<ValType> {
    use ValType::{I32, I64};
    vec![I64, I64, I64, I32, I32, arch.ptr_val_type(), I32]
}

pub(super) fn wrapper(arch: Arch, narrow: bool) -> Body {
    use I::{
        Call, End, F32ReinterpretI32, F64ReinterpretI64, GlobalGet, GlobalSet, I32Const,
        I32ReinterpretF32, I32WrapI64, I64ExtendI32U, I64ReinterpretF64, If, LocalGet, LocalSet,
        LocalTee, Unreachable,
    };
    const SUM: u32 = 3;
    const RESULT: u32 = 4;
    let mut body = Body::with_locals(vec![arch.ptr_val_type(), ValType::I64]);
    let (fraction, bias, words): (i32, i32, i32) =
        if narrow { (23, 127, 9) } else { (52, 1023, 66) };
    let bytes = (words.cast_unsigned() * 8).next_multiple_of(16);
    let mut code = vec![
        GlobalGet(0),
        arch.ptr_const(bytes + 16),
        arch.ptr_lt_u(),
        If(BlockType::Empty),
        Unreachable,
        End,
        GlobalGet(0),
        arch.ptr_const(bytes),
        arch.ptr_sub(),
        LocalTee(SUM),
        GlobalSet(0),
    ];
    for input in 0..3 {
        code.push(LocalGet(input));
        if narrow {
            code.extend([I32ReinterpretF32, I64ExtendI32U]);
        } else {
            code.push(I64ReinterpretF64);
        }
    }
    code.extend([
        I32Const(fraction),
        I32Const(bias),
        LocalGet(SUM),
        I32Const(words),
        Call(FMA_BITS),
        LocalSet(RESULT),
        LocalGet(SUM),
        arch.ptr_const(bytes),
        arch.ptr_add(),
        GlobalSet(0),
        LocalGet(RESULT),
    ]);
    if narrow {
        code.extend([I32WrapI64, F32ReinterpretI32]);
    } else {
        code.push(F64ReinterpretI64);
    }
    code.push(End);
    body.instructions = code;
    body
}

// These macros emit postfix Wasm from nested expressions while keeping local
// assignments and structured control flow visible in the lowering below.
macro_rules! expression {
    ($code:ident, (get $local:ident)) => { $code.push(I::LocalGet($local)); };
    ($code:ident, (small $value:expr)) => { $code.push(I::I32Const($value)); };
    ($code:ident, (word $value:expr)) => { $code.push(I::I64Const($value)); };
    ($code:ident, ($op:ident $($arg:tt)*)) => {
        $(expression!($code, $arg);)*
        $code.push(I::$op);
    };
}
macro_rules! assign {
    ($code:ident, $local:ident, $value:tt) => {{
        expression!($code, $value);
        $code.push(I::LocalSet($local));
    }};
}
macro_rules! return_if {
    ($code:ident, $test:tt, $value:tt) => {{
        expression!($code, $test);
        $code.push(I::If(BlockType::Empty));
        expression!($code, $value);
        $code.extend([I::Return, I::End]);
    }};
}

// Parameter and local ordinals are declared in Wasm order by this macro.
macro_rules! locals {
    ($body:ident; $($param:ident),+; $($local:ident: $ty:ident),+ $(,)?) => {
        let [$($param,)+ $($local,)+] =
            std::array::from_fn(|i| u32::try_from(i).expect("FMA local index"));
        let mut $body = Body::with_locals(vec![$(ValType::$ty),+]);
    };
}

fn sum_address(code: &mut Vec<I<'static>>, arch: Arch, sum: u32, index: u32) {
    code.extend([I::LocalGet(sum), I::LocalGet(index)]);
    if arch == Arch::Wasm64 {
        code.push(I::I64ExtendI32U);
    }
    code.extend([arch.ptr_const(3u32), arch.ptr_shl(), arch.ptr_add()]);
}

const LIMB: MemArg = MemArg {
    offset: 0,
    align: 3,
    memory_index: 0,
};

fn sum_load(code: &mut Vec<I<'static>>, arch: Arch, sum: u32, index: u32) {
    sum_address(code, arch, sum, index);
    code.push(I::I64Load(LIMB));
}

// The other half of a cross-limb shift must be zero for an aligned term:
// Wasm otherwise masks the shift count and performs a shift by zero.
fn cross_shift(code: &mut Vec<I<'static>>, value: u32, offset: u32) {
    code.extend([
        I::LocalGet(value),
        I::I64Const(64),
        I::LocalGet(offset),
        I::I64Sub,
        I::I64ShrU,
        I::I64Const(0),
        I::LocalGet(offset),
        I::I64Eqz,
        I::I32Eqz,
        I::Select,
    ]);
}

fn shifted_limb(code: &mut Vec<I<'static>>, relative: u32, limbs: &[u32]) {
    code.push(I::I64Const(0));
    for (index, &limb) in limbs.iter().enumerate() {
        code.extend([
            I::LocalGet(limb),
            I::LocalGet(relative),
            I::I32Const(i32::try_from(index).expect("FMA limb index")),
            I::I32Ne,
            I::Select,
        ]);
    }
}

pub(super) fn bits(arch: Arch) -> Body {
    use I::{
        Block, Br, BrIf, Drop, End, I32Const, I32Eqz, I32Ne, I32Sub, I32WrapI64, I64Add, I64And,
        I64Const, I64Eqz, I64LtS, I64Or, I64Shl, I64ShrU, I64Store, I64Sub, I64Xor, If, LocalGet,
        LocalSet, LocalTee, Loop, Return, Select,
    };
    locals!(body; x, y, z, fraction, bias, sum, words;
        f: I64, hidden: I64, mask: I64, inf: I64, sign: I64, nan: I64,
        product_sign: I64, addend_sign: I64, a: I64, b: I64, c: I64,
        ea: I32, eb: I32, ec: I32, min_shift: I32, p_shift: I32, q_shift: I32,
        low: I64, middle: I64, cross: I64, high: I64, a_lo: I64, b_lo: I64,
        a_hi: I64, b_hi: I64, p: I64, q: I64, p0: I64, p1: I64, p2: I64,
        q0: I64, q1: I64, invert: I64, carry: I64, index: I32, rel: I32,
        lhs: I64, rhs: I64, pair: I64, limb_value: I64, top: I32, shift: I32,
        word: I32, offset: I64, guard: I64, sticky: I64, rounded: I64,
    );
    let mut code = Vec::new();
    assign!(code, f, (I64ExtendI32U (get fraction)));
    assign!(code, hidden, (I64Shl (word 1) (get f)));
    assign!(code, mask, (I64Sub (get hidden) (word 1)));
    assign!(code, inf, (I64Shl (I64ExtendI32U (I32Add (I32Shl (get bias) (small 1)) (small 1))) (get f)));
    assign!(code, sign, (I64Add (get inf) (get hidden)));
    assign!(code, nan, (I64Or (get inf) (I64ShrU (get hidden) (word 1))));
    assign!(code, product_sign, (I64And (I64Xor (get x) (get y)) (get sign)));
    assign!(code, addend_sign, (I64And (get z) (get sign)));
    for (input, absolute) in [(x, a), (y, b), (z, c)] {
        code.extend([
            LocalGet(input),
            LocalGet(sign),
            I64Const(1),
            I64Sub,
            I64And,
            LocalSet(absolute),
        ]);
    }
    return_if!(code, (I32Or (I64GtU (get a) (get inf)) (I32Or (I64GtU (get b) (get inf)) (I64GtU (get c) (get inf)))), (get nan));
    expression!(code, (I32Or (I64Eq (get a) (get inf)) (I64Eq (get b) (get inf))));
    code.push(If(BlockType::Empty));
    return_if!(code, (I32Or (I64Eqz (get a)) (I32Or (I64Eqz (get b)) (I32And (I64Eq (get c) (get inf)) (I64Ne (get product_sign) (get addend_sign))))), (get nan));
    expression!(code, (I64Or (get product_sign) (get inf)));
    code.extend([Return, End]);
    return_if!(code, (I64Eq (get c) (get inf)), (get z));
    return_if!(code, (I32Or (I64Eqz (get a)) (I64Eqz (get b))), (Select (I64And (get product_sign) (get addend_sign)) (get z) (I64Eqz (get c))));

    // Decode finite significands and place each term on the same fixed-point scale.
    for (value, exponent) in [(a, ea), (b, eb), (c, ec)] {
        code.extend([
            LocalGet(value),
            LocalGet(f),
            I64ShrU,
            I32WrapI64,
            LocalTee(exponent),
            Drop,
            LocalGet(value),
            LocalGet(mask),
            I64And,
            I64Const(0),
            LocalGet(hidden),
            LocalGet(exponent),
            I32Eqz,
            Select,
            I64Or,
            LocalSet(value),
            LocalGet(exponent),
            LocalGet(exponent),
            I32Const(0),
            I32Ne,
            I32Sub,
            LocalSet(exponent),
        ]);
    }
    assign!(code, min_shift, (I32Sub (I32Add (get bias) (get fraction)) (small 1)));
    assign!(code, p_shift, (I32Add (get ea) (get eb)));
    assign!(code, q_shift, (I32Add (get min_shift) (get ec)));
    assign!(code, p, (I64ExtendI32U (I32And (get p_shift) (small 63))));
    assign!(code, q, (I64ExtendI32U (I32And (get q_shift) (small 63))));
    assign!(code, p_shift, (I32ShrU (get p_shift) (small 6)));
    assign!(code, q_shift, (I32ShrU (get q_shift) (small 6)));

    // Multiply the 53-bit significands with 32-bit halves and retain all 106 bits.
    assign!(code, a_lo, (I64And (get a) (word 0xffff_ffff)));
    assign!(code, b_lo, (I64And (get b) (word 0xffff_ffff)));
    assign!(code, a_hi, (I64ShrU (get a) (word 32)));
    assign!(code, b_hi, (I64ShrU (get b) (word 32)));
    assign!(code, low, (I64Mul (get a_lo) (get b_lo)));
    assign!(code, middle, (I64Add (I64Mul (get a_hi) (get b_lo)) (I64ShrU (get low) (word 32))));
    assign!(code, cross, (I64Add (I64Mul (get a_lo) (get b_hi)) (I64And (get middle) (word 0xffff_ffff))));
    assign!(code, high, (I64Add (I64Mul (get a_hi) (get b_hi)) (I64Add (I64ShrU (get middle) (word 32)) (I64ShrU (get cross) (word 32)))));
    assign!(code, low, (I64Or (I64Shl (get cross) (word 32)) (I64And (get low) (word 0xffff_ffff))));
    assign!(code, p0, (I64Shl (get low) (get p)));
    expression!(code, (I64Shl (get high) (get p)));
    cross_shift(&mut code, low, p);
    code.extend([I64Or, LocalSet(p1)]);
    cross_shift(&mut code, high, p);
    code.push(LocalSet(p2));
    assign!(code, q0, (I64Shl (get c) (get q)));
    cross_shift(&mut code, c, q);
    code.push(LocalSet(q1));

    // Accumulate in the direction of the product sign. Opposite signs use
    // the two's complement of the addend over the entire accumulator.
    assign!(code, invert, (Select (word -1) (word 0) (I64Ne (get product_sign) (get addend_sign))));
    assign!(code, carry, (I64And (get invert) (word 1)));
    code.push(Loop(BlockType::Empty));
    assign!(code, rel, (I32Sub (get index) (get p_shift)));
    shifted_limb(&mut code, rel, &[p0, p1, p2]);
    code.push(LocalSet(lhs));
    assign!(code, rel, (I32Sub (get index) (get q_shift)));
    shifted_limb(&mut code, rel, &[q0, q1]);
    code.extend([LocalGet(invert), I64Xor, LocalSet(rhs)]);
    assign!(code, pair, (I64Add (get lhs) (get rhs)));
    assign!(code, limb_value, (I64Add (get pair) (get carry)));
    sum_address(&mut code, arch, sum, index);
    code.extend([LocalGet(limb_value), I64Store(LIMB)]);
    assign!(code, carry, (I64ExtendI32U (I32Or (I64LtU (get pair) (get lhs)) (I64LtU (get limb_value) (get pair)))));
    next_limb(&mut code, index, words);

    assign!(code, top, (I32Sub (get words) (small 1)));
    sum_load(&mut code, arch, sum, top);
    code.extend([I64Const(0), I64LtS, If(BlockType::Empty)]);
    assign!(code, product_sign, (I64Xor (get product_sign) (get sign)));
    assign!(code, carry, (word 1));
    assign!(code, index, (small 0));
    code.push(Loop(BlockType::Empty));
    sum_address(&mut code, arch, sum, index);
    sum_load(&mut code, arch, sum, index);
    code.extend([
        I64Const(-1),
        I64Xor,
        LocalGet(carry),
        I64Add,
        LocalTee(limb_value),
        I64Store(LIMB),
    ]);
    assign!(code, carry, (I64ExtendI32U (I64LtU (get limb_value) (get carry))));
    next_limb(&mut code, index, words);
    code.push(End);

    // Find the leading bit, preserving the subnormal exponent floor.
    code.extend([Block(BlockType::Empty), Loop(BlockType::Empty)]);
    return_if!(code, (I32LtS (get top) (small 0)), (word 0));
    sum_load(&mut code, arch, sum, top);
    code.extend([LocalTee(limb_value), I64Eqz, I32Eqz, BrIf(1)]);
    assign!(code, top, (I32Sub (get top) (small 1)));
    code.extend([Br(0), End, End]);
    assign!(code, shift, (I32Sub (I32Sub (I32Add (I32Shl (get top) (small 6)) (small 63)) (I32WrapI64 (I64Clz (get limb_value)))) (get fraction)));
    assign!(code, shift, (Select (get shift) (get min_shift) (I32GtS (get shift) (get min_shift))));

    // Round to nearest even using the guard bit and every lower limb.
    assign!(code, word, (I32ShrU (get shift) (small 6)));
    assign!(code, offset, (I64ExtendI32U (I32And (get shift) (small 63))));
    sum_load(&mut code, arch, sum, word);
    code.extend([LocalGet(offset), I64ShrU, LocalSet(rounded)]);
    expression!(code, (I32And (I32Eqz (I64Eqz (get offset))) (I32LtU (get word) (get top))));
    code.push(If(BlockType::Empty));
    assign!(code, index, (I32Add (get word) (small 1)));
    sum_load(&mut code, arch, sum, index);
    expression!(code, (I64Sub (word 64) (get offset)));
    code.extend([I64Shl, LocalGet(rounded), I64Or, LocalSet(rounded), End]);
    assign!(code, index, (I32Sub (get shift) (small 1)));
    assign!(code, word, (I32ShrU (get index) (small 6)));
    assign!(code, guard, (I64Shl (word 1) (I64ExtendI32U (I32And (get index) (small 63)))));
    sum_load(&mut code, arch, sum, word);
    code.extend([
        LocalTee(limb_value),
        LocalGet(guard),
        I64And,
        I64Eqz,
        I32Eqz,
        If(BlockType::Empty),
    ]);
    assign!(code, sticky, (I64And (get limb_value) (I64Sub (get guard) (word 1))));
    assign!(code, index, (small 0));
    code.extend([Block(BlockType::Empty), Loop(BlockType::Empty)]);
    expression!(code, (I32Or (I32GeU (get index) (get word)) (I32Eqz (I64Eqz (get sticky)))));
    code.push(BrIf(1));
    sum_load(&mut code, arch, sum, index);
    code.push(LocalSet(sticky));
    assign!(code, index, (I32Add (get index) (small 1)));
    code.extend([Br(0), End, End]);
    assign!(code, rounded, (I64Add (get rounded) (I64ExtendI32U (I32Eqz (I64Eqz (I64Or (get sticky) (I64And (get rounded) (word 1))))))));
    code.push(End);
    assign!(code, limb_value, (I64Add (I64Shl (I64ExtendI32U (I32Sub (get shift) (get min_shift))) (get f)) (get rounded)));
    expression!(code, (I64Or (get product_sign) (Select (get inf) (get limb_value) (I64GeU (get limb_value) (get inf)))));
    code.push(End);
    body.instructions = code;
    body
}

fn next_limb(code: &mut Vec<I<'static>>, index: u32, limit: u32) {
    use I::{BrIf, End, I32Add, I32Const, I32LtU, LocalGet, LocalTee};
    code.extend([
        LocalGet(index),
        I32Const(1),
        I32Add,
        LocalTee(index),
        LocalGet(limit),
        I32LtU,
        BrIf(0),
        End,
    ]);
}

import Zeo

open Zeo Zeo.Word

private abbrev i1 := IntType.i 1
private abbrev u1 := IntType.u 1
private abbrev i7 := IntType.i 7
private abbrev u7 := IntType.u 7
private abbrev i64 := IntType.i 64
private abbrev u64 := IntType.u 64
private abbrev i65 := IntType.i 65
private abbrev u65 := IntType.u 65
private abbrev i128 := IntType.i 128
private abbrev u128 := IntType.u 128

private def binaryCase (ty : IntType) (mode : OverflowMode) (op : BinaryOp)
    (a b : Int) : Outcome Int :=
  toInt <$> binary mode op (ofInt ty a) (ofInt ty b)

private def shiftCase (ty : IntType) (mode : OverflowMode) (op : ShiftOp)
    (value : Int) (countTy : IntType) (count : Int) : Outcome Int :=
  toInt <$> shift mode op (ofInt ty value) (ofInt countTy count)

private def divideZero : Eval σ σ ρ (Word i7) :=
  Eval.lift (binary .trap .div (ofInt i7 1) (ofInt i7 0))

private def overflow : Eval σ σ ρ (Word i7) :=
  Eval.lift (binary .trap .add (ofInt i7 63) (ofInt i7 1))

private def boolResult (value : Bool) : Int := if value then 1 else 0

private def shortCircuit : Outcome Int :=
  let right := Eval.bind divideZero fun value => Eval.pure (eq value (ofInt i7 0))
  Eval.run (Eval.bind (Eval.andThen (Eval.pure false) right) fun left =>
    Eval.bind (Eval.orElse (Eval.pure true) right) fun value =>
      Eval.pure (boolResult (!left && value))) ()

private structure Point where
  x : Word i7
  y : Word i7

private inductive Reading where
  | missing
  | number (value : Word i7)
  | point (value : Point)

private def bump (value : Word i7) : Outcome (Word i7) :=
  Eval.run (Eval.lift (binary .trap .add value (ofInt i7 1))) ()

private def readReading (input : Reading) : Outcome (Word i7) :=
  let body : Eval (Cell (Word i7) false × Cell (Word i7) false) (Point × Word i7) (Word i7) (Word i7) :=
    Eval.bind (Eval.assign (Eval.pure (ofInt i7 3)) (fun value store => (Cell.ready value, store.2))) fun () =>
    Eval.bind (Eval.read (fun store => store.1.read)) fun x =>
    Eval.bind (Eval.assign (Eval.lift (bump x)) (fun y store => (Point.mk store.1.read y, ofInt i7 0))) fun () =>
    Eval.bind (Eval.matchOn (Eval.pure input) fun
      | .missing => Eval.pure ()
      | .point p => Eval.assign (Eval.pure p) (fun point store => (point, store.2))
      | .number payload =>
        Eval.guarded
          (Eval.bind (Eval.assign (Eval.pure (ofInt i7 1)) (fun n store => (store.1, n))) fun () =>
            Eval.pure (lt payload (ofInt i7 0)))
          (Eval.return_ payload)
          (Eval.scope (fun outer => (outer, ofInt i7 9)) Prod.fst
            (Eval.compoundAssign (Eval.read Prod.snd) (fun store => store.1.1.y)
              (fun value store => (({ store.1.1 with y := value }, store.1.2), store.2))
              (binary .trap .add)))) fun () =>
    Eval.bind (Eval.read id) fun store =>
      Eval.lift (binary .trap .add store.1.y store.2)
  Eval.run body (.empty, .empty)

private def earlyReturn : Outcome Int :=
  let argument : Eval Unit Unit Int Int :=
    Eval.scope id id (Eval.return_ 17)
  Eval.run (Eval.bind argument fun _ => Eval.lift (.failed .divisionByZero)) ()

private def rhsBeforeDestination : Outcome Int :=
  Eval.run (Eval.bind
    (Eval.compoundAssign (Eval.bind
      (Eval.assign (Eval.pure (ofInt i7 10)) (fun value _ => value)) fun () =>
        Eval.pure (ofInt i7 2))
      id (fun value _ => value) (binary .trap .add))
    fun () => Eval.read toInt) (ofInt i7 3)

private def successfulOption : Outcome Int :=
  let result := checkedBinary .add (ofInt i7 63) (ofInt i7 1)
  .ok (toInt (result.getD (ofInt i7 39)))

private def eagerFallback : Outcome Int :=
  let original := some (ofInt i7 2)
  Eval.run (Eval.bind divideZero fun fallback => Eval.pure (toInt (original.getD fallback))) ()

private def witnesses : List (String × Outcome Int) :=
  [ ("signed_one_bit", binaryCase i1 .trap .rem (-1) (-1))
  , ("signed_one_bit_division", binaryCase i1 .trap .div (-1) (-1))
  , ("unsigned_one_bit", binaryCase u1 .wrap .add 1 1)
  , ("unsigned_one_bit_negation", toInt <$> neg .trap (ofInt u1 1))
  , ("signed_narrow_division", binaryCase i7 .trap .div (-7) 2)
  , ("signed_narrow_remainder", binaryCase i7 .trap .rem (-7) 2)
  , ("signed_negative_divisor", binaryCase i7 .trap .div 7 (-2))
  , ("unsigned_narrow_underflow", binaryCase u7 .trap .sub 0 1)
  , ("signed_narrow_saturating_mul", binaryCase i7 .saturate .mul (-40) 2)
  , ("signed_narrow_wrapping_neg", toInt <$> neg .wrap (ofInt i7 (-64)))
  , ("signed_narrow_bitwise",
       .ok (toInt (bitAnd (bitXor (bitNot (ofInt i7 2)) (ofInt i7 3))
         (bitOr (ofInt i7 (-64)) (ofInt i7 15)))))
  , ("signed_narrow_comparisons",
       let a := ofInt i7 (-1); let b := ofInt i7 1
       .ok (boolResult (lt a b && le a a && gt b a && ge a a && ne a b && eq a a)))
  , ("signed_64_min_remainder", binaryCase i64 .trap .rem (-9223372036854775808) (-1))
  , ("signed_64_min_wrapping_div", binaryCase i64 .wrap .div (-9223372036854775808) (-1))
  , ("signed_64_min_saturating_div", binaryCase i64 .saturate .div (-9223372036854775808) (-1))
  , ("unsigned_64_wrapping_add", binaryCase u64 .wrap .add 18446744073709551615 1)
  , ("signed_65_min_division", binaryCase i65 .trap .div (-18446744073709551616) (-1))
  , ("signed_65_min_remainder", binaryCase i65 .trap .rem (-18446744073709551616) (-1))
  , ("signed_65_min_wrapping_div", binaryCase i65 .wrap .div (-18446744073709551616) (-1))
  , ("signed_65_min_saturating_div", binaryCase i65 .saturate .div (-18446744073709551616) (-1))
  , ("signed_65_arithmetic_right", shiftCase i65 .trap .right (-3) u64 1)
  , ("unsigned_65_logical_right", shiftCase u65 .trap .right 18446744073709551616 i7 1)
  , ("signed_128_valid_shift", shiftCase i128 .trap .left (-1) u7 127)
  , ("signed_128_shift_overflow", shiftCase i128 .trap .left 1 u7 127)
  , ("signed_128_negative_shift", shiftCase i128 .wrap .left 1 i65 (-1))
  , ("unsigned_128_large_shift", shiftCase u128 .saturate .right 0 u128 128)
  , ("unsigned_128_huge_shift", shiftCase u128 .trap .left 0 u128 340282366920938463463374607431768211455)
  , ("unsigned_128_remainder_zero_divisor", binaryCase u128 .wrap .rem 5 0)
  , ("signed_narrow_divide_zero", binaryCase i7 .saturate .div (-1) 0)
  , ("checked_none_value", successfulOption)
  , ("checked_div_min_none",
       .ok (boolResult (checkedBinary .div (ofInt i65 (-18446744073709551616)) (ofInt i65 (-1))).isNone))
  , ("checked_shift_none",
       .ok (boolResult (checkedShift .left (ofInt i7 1) (ofInt i65 (-1))).isNone))
  , ("checked_neg_some", .ok (toInt ((checkedNeg (ofInt i7 (-1))).getD (ofInt i7 0))))
  , ("exact_wide_some", .ok (toInt ((exact i65 (ofInt u64 18446744073709551615)).getD (ofInt i65 0))))
  , ("exact_narrow_none", .ok (boolResult (exact u7 (ofInt i65 (-1))).isNone))
  , ("asserted_conversion", toInt <$> assertExact u7 (ofInt i128 128))
  , ("asserted_conversion_ok", toInt <$> assertExact i128 (ofInt i7 (-1)))
  , ("truncate_sign_extension", .ok (toInt (truncate u65 (ofInt i7 (-1)))))
  , ("truncate_narrow_signed", .ok (toInt (truncate i7 (ofInt u128 340282366920938463463374607431768211455))))
  , ("folded_exact_none", .ok (boolResult (exact u7 (ofInt i65 128)).isNone))
  , ("short_circuit", shortCircuit)
  , ("eager_fallback", eagerFallback)
  , ("checked_argument_failure", Eval.run (Eval.bind overflow fun arg =>
       Eval.pure (toInt ((checkedBinary .div arg (ofInt i7 0)).getD (ofInt i7 0)))) ())
  , ("first_argument_failure", Eval.run (Eval.bind divideZero fun _ =>
       Eval.bind overflow fun value => Eval.pure (toInt value)) ())
  , ("guarded_scope", toInt <$> readReading (.number (ofInt i7 5)))
  , ("guarded_return", toInt <$> readReading (.number (ofInt i7 (-2))))
  , ("record_payload", toInt <$> readReading (.point ⟨ofInt i7 20, ofInt i7 21⟩))
  , ("failed_guard", Eval.run (Eval.matchOn (Eval.pure (Reading.number (ofInt i7 0))) fun
       | .number _ => Eval.guarded
           (Eval.bind divideZero fun value => Eval.pure (eq value (ofInt i7 0)))
           (Eval.pure 1) (Eval.pure 2)
       | _ => Eval.pure 3) ())
  , ("early_return", earlyReturn)
  , ("rhs_before_destination", rhsBeforeDestination)
  ]

def main : IO Unit :=
  for (name, result) in witnesses do
    let text := match result with
      | .ok value => toString value
      | .failed .integerOverflow => "integer overflow"
      | .failed .divisionByZero => "division by zero"
      | .failed .invalidShiftCount => "invalid shift count"
      | .failed .numericConversionFailed => "numeric conversion failed"
      | .failed .arrayIndexOutOfBounds => "array index out of bounds"
      | .failed .sliceIndexOutOfBounds => "slice index out of bounds"
      | .failed .subsliceOutOfBounds => "subslice out of bounds"
    IO.println s!"{name}\t{text}"

import Zeo.Outcome

namespace Zeo

structure IntType where
  width : Nat
  isSigned : Bool
  valid : 1 ≤ width ∧ width ≤ 128 := by decide

namespace IntType

def i (width : Nat) (valid : 1 ≤ width ∧ width ≤ 128 := by decide) : IntType :=
  ⟨width, true, valid⟩

def u (width : Nat) (valid : 1 ≤ width ∧ width ≤ 128 := by decide) : IntType :=
  ⟨width, false, valid⟩

def lower (ty : IntType) : Int :=
  if ty.isSigned then -(2 ^ (ty.width - 1)) else 0

def upper (ty : IntType) : Int :=
  (if ty.isSigned then 2 ^ (ty.width - 1) else 2 ^ ty.width) - 1

def Fits (ty : IntType) (value : Int) : Prop :=
  ty.lower ≤ value ∧ value ≤ ty.upper

instance (ty : IntType) (value : Int) : Decidable (ty.Fits value) :=
  inferInstanceAs (Decidable (_ ∧ _))

end IntType

structure Word (ty : IntType) where
  bits : BitVec ty.width
  deriving DecidableEq, Repr

def toInt {ty : IntType} (value : Word ty) : Int :=
  if ty.isSigned then value.bits.toInt else value.bits.toNat

inductive OverflowMode where
  | trap
  | wrap
  | saturate
  deriving DecidableEq, Repr

inductive BinaryOp where
  | add | sub | mul | div | rem

inductive ShiftOp where
  | left | right

namespace Word

/-- Encode modulo the logical width. Use for checked literals and truncation. -/
def ofInt (ty : IntType) (value : Int) : Word ty :=
  ⟨BitVec.ofInt ty.width value⟩

theorem toInt_fits {ty : IntType} (value : Word ty) : ty.Fits (toInt value) := by
  cases signedness : ty.isSigned with
  | false =>
    have below : (value.bits.toNat : Int) < 2 ^ ty.width := by
      exact_mod_cast value.bits.isLt
    simp only [IntType.Fits, IntType.lower, IntType.upper, toInt, signedness, Bool.false_eq_true, if_false]
    omega
  | true =>
    simpa [IntType.Fits, IntType.lower, IntType.upper, toInt, signedness] using
      And.intro (BitVec.le_toInt value.bits) (BitVec.toInt_le (x := value.bits))

theorem toInt_ofInt {ty : IntType} {value : Int} (fits : ty.Fits value) :
    toInt (ofInt ty value) = value := by
  have positive : 0 < ty.width := ty.valid.1
  cases signedness : ty.isSigned with
  | false =>
    simp [IntType.Fits, IntType.lower, IntType.upper, signedness] at fits
    have below : value < 2 ^ ty.width := by omega
    simp [toInt, ofInt, signedness, BitVec.toNat_ofInt, Int.emod_eq_of_lt fits.1 below,
      Int.toNat_of_nonneg fits.1]
  | true =>
    simp [IntType.Fits, IntType.lower, IntType.upper, signedness] at fits
    have below : value < 2 ^ (ty.width - 1) := by omega
    simpa [toInt, ofInt, signedness] using BitVec.toInt_ofInt_eq_self positive fits.1 below

def finish (ty : IntType) (mode : OverflowMode) (value : Int) : Outcome (Word ty) :=
  match mode with
  | .trap => if ty.Fits value then .ok (ofInt ty value) else .failed .integerOverflow
  | .wrap => .ok (ofInt ty value)
  | .saturate =>
    let clamped := if value < ty.lower then ty.lower else if ty.upper < value then ty.upper else value
    .ok (ofInt ty clamped)

theorem finish_of_fits (mode : OverflowMode) {ty : IntType} {value : Int}
    (fits : ty.Fits value) : finish ty mode value = .ok (ofInt ty value) := by
  cases mode <;> simp [finish, fits, Int.not_lt.mpr fits.1, Int.not_lt.mpr fits.2]

private def checked : Outcome α → Option α
  | .ok value => some value
  | .failed _ => none

def binary {ty : IntType} (mode : OverflowMode) (op : BinaryOp)
    (left right : Word ty) : Outcome (Word ty) :=
  let a := toInt left
  let b := toInt right
  match op with
  | .add => finish ty mode (a + b)
  | .sub => finish ty mode (a - b)
  | .mul => finish ty mode (a * b)
  | .div => if b = 0 then .failed .divisionByZero else finish ty mode (a.tdiv b)
  | .rem => if b = 0 then .failed .divisionByZero else .ok (ofInt ty (a.tmod b))

@[simp] theorem div_by_zero {ty : IntType} (mode : OverflowMode) (left : Word ty)
    {right : Word ty} (zero : toInt right = 0) :
    binary mode .div left right = .failed .divisionByZero := by
  simp [binary, zero]

def checkedBinary {ty : IntType} (op : BinaryOp) (left right : Word ty) : Option (Word ty) :=
  checked (binary .trap op left right)

def neg {ty : IntType} (mode : OverflowMode) (value : Word ty) : Outcome (Word ty) :=
  finish ty mode (-toInt value)

def checkedNeg {ty : IntType} (value : Word ty) : Option (Word ty) :=
  checked (neg .trap value)

def shift {ty countTy : IntType} (mode : OverflowMode) (op : ShiftOp)
    (value : Word ty) (count : Word countTy) : Outcome (Word ty) :=
  let amount := toInt count
  if amount < 0 ∨ (ty.width : Int) ≤ amount then
    .failed .invalidShiftCount
  else
    let factor : Int := 2 ^ amount.toNat
    match op with
    | .left => finish ty mode (toInt value * factor)
    | .right => .ok (ofInt ty (toInt value / factor))

theorem shift_invalid {ty countTy : IntType} (mode : OverflowMode) (op : ShiftOp)
    (value : Word ty) {count : Word countTy} (invalid : toInt count < 0 ∨ (ty.width : Int) ≤ toInt count) :
    shift mode op value count = .failed .invalidShiftCount := by
  simp [shift, invalid]

def checkedShift {ty countTy : IntType} (op : ShiftOp)
    (value : Word ty) (count : Word countTy) : Option (Word ty) :=
  checked (shift .trap op value count)

def bitNot {ty : IntType} (value : Word ty) : Word ty := ⟨~~~value.bits⟩
def bitAnd {ty : IntType} (a b : Word ty) : Word ty := ⟨a.bits &&& b.bits⟩
def bitOr {ty : IntType} (a b : Word ty) : Word ty := ⟨a.bits ||| b.bits⟩
def bitXor {ty : IntType} (a b : Word ty) : Word ty := ⟨a.bits ^^^ b.bits⟩

def eq {ty : IntType} (a b : Word ty) : Bool := decide (a = b)
def ne {ty : IntType} (a b : Word ty) : Bool := !eq a b
def lt {ty : IntType} (a b : Word ty) : Bool := decide (toInt a < toInt b)
def le {ty : IntType} (a b : Word ty) : Bool := decide (toInt a ≤ toInt b)
def gt {ty : IntType} (a b : Word ty) : Bool := lt b a
def ge {ty : IntType} (a b : Word ty) : Bool := le b a

def truncate {src : IntType} (dst : IntType) (value : Word src) : Word dst :=
  ofInt dst (toInt value)

def exact {src : IntType} (dst : IntType) (value : Word src) : Option (Word dst) :=
  if dst.Fits (toInt value) then some (truncate dst value) else none

def assertExact {src : IntType} (dst : IntType) (value : Word src) : Outcome (Word dst) :=
  match exact dst value with
  | some result => .ok result
  | none => .failed .numericConversionFailed

theorem exact_preserves_value {src dst : IntType} {value : Word src} {result : Word dst}
    (success : exact dst value = some result) : toInt result = toInt value := by
  unfold exact at success
  split at success
  · next fits =>
    cases success
    exact toInt_ofInt fits
  · contradiction

end Word
end Zeo

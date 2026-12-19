import Zeo.Integer

namespace Zeo

structure FixedArray (α : Type) (length : Nat) where
  items : List α
  size_eq : items.length = length
  deriving DecidableEq, Repr

/-- Contents of a valid, stable view on the checked native target. -/
structure ReadOnlySlice (α : Type) (bits : Nat) where
  items : List α
  size_fits : items.length < 2 ^ bits
  deriving DecidableEq, Repr

private def read (items : List α) (index : Int) (failure : Failure) : Outcome α :=
  if index < 0 then .failed failure
  else match items[index.toNat]? with
    | some value => .ok value
    | none => .failed failure

namespace FixedArray

def replicate (value : α) (length : Nat) : FixedArray α length :=
  ⟨List.replicate length value, List.length_replicate⟩

def append (left : FixedArray α m) (right : FixedArray α n) : FixedArray α (m + n) :=
  ⟨left.items ++ right.items, by simp [left.size_eq, right.size_eq]⟩

def get (array : FixedArray α length) (index : Int) : Outcome α :=
  read array.items index .arrayIndexOutOfBounds

def set (array : FixedArray α length) (index : Int) (value : α) :
    Outcome (FixedArray α length) :=
  if index < 0 ∨ index.toNat ≥ length then .failed .arrayIndexOutOfBounds
  else .ok ⟨array.items.set index.toNat value, by simp [array.size_eq]⟩

end FixedArray

namespace ReadOnlySlice

def ofArray (array : FixedArray α length) (fits : length < 2 ^ bits) : ReadOnlySlice α bits :=
  ⟨array.items, by simpa [array.size_eq] using fits⟩

def length (slice : ReadOnlySlice α bits) : Nat := slice.items.length

def lengthWord (slice : ReadOnlySlice α bits) (valid : 1 ≤ bits ∧ bits ≤ 128) :
    Word (IntType.u bits valid) :=
  ⟨⟨⟨slice.length, slice.size_fits⟩⟩⟩

theorem toInt_lengthWord (slice : ReadOnlySlice α bits) (valid : 1 ≤ bits ∧ bits ≤ 128) :
    toInt (slice.lengthWord valid) = (slice.length : Int) := rfl

theorem incrementIndex (slice : ReadOnlySlice α bits) (valid : 1 ≤ bits ∧ bits ≤ 128)
    (index : Word (IntType.u bits valid)) (inside : toInt index < (slice.length : Int)) :
    ∃ next, Word.binary .trap .add index (Word.ofInt _ 1) = .ok next ∧
      toInt next = toInt index + 1 := by
  have bound := (Word.toInt_fits (slice.lengthWord valid)).2
  rw [toInt_lengthWord] at bound
  have nonneg : 0 ≤ toInt index := (Word.toInt_fits index).1
  have fits : (IntType.u bits valid).Fits (toInt index + 1) := by
    change 0 ≤ toInt index + 1 ∧ toInt index + 1 ≤ (IntType.u bits valid).upper
    omega
  have oneFits : (IntType.u bits valid).Fits 1 := by
    have below : 1 < (2 : Nat) ^ bits := Nat.one_lt_two_pow (by omega)
    have belowInt : (1 : Int) < (2 : Int) ^ bits := by exact_mod_cast below
    change 0 ≤ (1 : Int) ∧ 1 ≤ (2 : Int) ^ bits - 1
    omega
  refine ⟨Word.ofInt _ (toInt index + 1), ?_, Word.toInt_ofInt fits⟩
  unfold Word.binary
  rw [Word.toInt_ofInt oneFits]
  exact Word.finish_of_fits .trap fits

def get (slice : ReadOnlySlice α bits) (index : Int) : Outcome α :=
  read slice.items index .sliceIndexOutOfBounds

theorem get_of_lt (slice : ReadOnlySlice α bits) (index : Nat) (inside : index < slice.length) :
    slice.get index = .ok (getElem slice.items index inside) := by
  simp [get, read, List.getElem?_eq_getElem inside]

def sub (slice : ReadOnlySlice α bits) (start count : Nat) :
    Outcome (ReadOnlySlice α bits) :=
  if start ≤ slice.length ∧ count ≤ slice.length - start then
    .ok ⟨(slice.items.drop start).take count, by
      have fits := slice.size_fits
      simp only [List.length_take, List.length_drop]
      exact Nat.lt_of_le_of_lt (Nat.le_trans (Nat.min_le_right ..) (Nat.sub_le ..)) fits⟩
  else .failed .subsliceOutOfBounds

end ReadOnlySlice
end Zeo

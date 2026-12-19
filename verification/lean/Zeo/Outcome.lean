namespace Zeo

inductive Failure where
  | integerOverflow
  | divisionByZero
  | invalidShiftCount
  | numericConversionFailed
  | arrayIndexOutOfBounds
  | sliceIndexOutOfBounds
  | subsliceOutOfBounds
  deriving DecidableEq, Repr

inductive Outcome (α : Type) where
  | ok (value : α)
  | failed (reason : Failure)
  deriving DecidableEq, Repr

namespace Outcome

def bind (outcome : Outcome α) (next : α → Outcome β) : Outcome β :=
  match outcome with
  | .ok value => next value
  | .failed reason => .failed reason

instance : Monad Outcome where
  pure := .ok
  bind := bind

@[simp] theorem bind_ok (value : α) (next : α → Outcome β) :
    bind (.ok value) next = next value := rfl

@[simp] theorem bind_failed (reason : Failure) (next : α → Outcome β) :
    bind (.failed reason) next = .failed reason := rfl

end Outcome
end Zeo

import Zeo.Outcome

namespace Zeo

/-- Observe a single call in a checked body, preserving ordinary outcomes. -/
inductive ContractObservation (α : Type) where
  | ok (value : α)
  | failed (reason : Failure)
  | unmet
  deriving DecidableEq, Repr

namespace ContractObservation

def bindOutcome (outcome : Outcome α) (next : α → ContractObservation β) :
    ContractObservation β :=
  match outcome with
  | .ok value => next value
  | .failed reason => .failed reason

@[simp] theorem bindOutcome_ok (value : α) (next : α → ContractObservation β) :
    bindOutcome (.ok value) next = next value := rfl

@[simp] theorem bindOutcome_failed (reason : Failure) (next : α → ContractObservation β) :
    bindOutcome (.failed reason) next = .failed reason := rfl

end ContractObservation
end Zeo

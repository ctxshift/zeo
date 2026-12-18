import Zeo.Outcome

namespace Zeo

/-- A scalar slot or a leaf of a partially initialized plain record. -/
inductive Cell (α : Type) : Bool → Type where
  | empty : Cell α false
  | ready (value : α) : Cell α true

def Cell.read : Cell α true → α
  | .ready value => value

/-- Only continuation needs a local store. Zeo returns and failures exit the function. -/
inductive Step (σ ρ α : Type) where
  | next (value : α) (store : σ)
  | returned (value : ρ)
  | failed (reason : Failure)

/-- Input and output stores may differ, for example when a write initializes a field. -/
def Eval (σ τ ρ α : Type) : Type := σ → Step τ ρ α

namespace Eval

def pure (value : α) : Eval σ σ ρ α :=
  fun store => .next value store

def bind (first : Eval σ τ ρ α) (next : α → Eval τ υ ρ β) : Eval σ υ ρ β :=
  fun store =>
    match first store with
    | .next value updated => next value updated
    | .returned value => .returned value
    | .failed reason => .failed reason

def lift (outcome : Outcome α) : Eval σ σ ρ α :=
  fun store =>
    match outcome with
    | .ok value => .next value store
    | .failed reason => .failed reason

def return_ (value : ρ) : Eval σ τ ρ α :=
  fun _ => .returned value

def read (get : σ → α) : Eval σ σ ρ α :=
  fun store => .next (get store) store

def assign (rhs : Eval σ τ ρ α) (set : α → τ → υ) : Eval σ υ ρ Unit :=
  bind rhs fun value store => .next () (set value store)

def compoundAssign (rhs : Eval σ τ ρ β) (get : τ → α) (set : α → τ → υ)
    (op : α → β → Outcome α) : Eval σ υ ρ Unit :=
  bind rhs fun value store =>
    match op (get store) value with
    | .ok result => .next () (set result store)
    | .failed reason => .failed reason

/-- A lexical scope can add locals on entry and drop them on normal exit. -/
def scope (enter : σ → ι) (leave : κ → τ) (body : Eval ι κ ρ α) : Eval σ τ ρ α :=
  fun store =>
    match body (enter store) with
    | .next value updated => .next value (leave updated)
    | .returned value => .returned value
    | .failed reason => .failed reason

def branch (condition : Eval σ τ ρ Bool) (yes no : Eval τ υ ρ α) : Eval σ υ ρ α :=
  bind condition fun value => if value then yes else no

def andThen (left : Eval σ τ ρ Bool) (right : Eval τ τ ρ Bool) : Eval σ τ ρ Bool :=
  branch left right (pure false)

def orElse (left : Eval σ τ ρ Bool) (right : Eval τ τ ρ Bool) : Eval σ τ ρ Bool :=
  branch left (pure true) right

/-- Evaluate a scrutinee once, then select arms using Lean pattern matching. -/
def matchOn (scrutinee : Eval σ τ ρ α) (arms : α → Eval τ υ ρ β) : Eval σ υ ρ β :=
  bind scrutinee arms

/-- On a false guard the next arm continues with the guard's updated store. -/
def guarded (guard : Eval σ τ ρ Bool) (body nextArm : Eval τ υ ρ α) : Eval σ υ ρ α :=
  branch guard body nextArm

/-- Seal a function body. Lift the resulting outcome at a call site after its arguments. -/
def run (body : Eval σ τ ρ ρ) (initial : σ) : Outcome ρ :=
  match body initial with
  | .next value _ | .returned value => .ok value
  | .failed reason => .failed reason

@[simp] theorem bind_pure (value : α) (next : α → Eval σ τ ρ β) :
    bind (pure value) next = next value := rfl

@[simp] theorem bind_return (value : ρ) (next : α → Eval τ υ ρ β) :
    bind (return_ (σ := σ) value) next = return_ value := rfl

@[simp] theorem bind_failed (reason : Failure) (next : α → Eval σ τ ρ β) :
    bind (lift (.failed reason)) next = fun _ => .failed reason := rfl

@[simp] theorem run_pure (value : ρ) (store : σ) :
    run (pure value) store = .ok value := rfl

@[simp] theorem run_return (value : ρ) (store : σ) :
    run (return_ (τ := τ) value) store = .ok value := rfl

@[simp] theorem run_lift (outcome : Outcome ρ) (store : σ) :
    run (lift outcome) store = outcome := by
  cases outcome <;> rfl

end Eval
end Zeo

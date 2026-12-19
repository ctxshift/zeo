import Zeo.Law

namespace Zeo.Recursion

/-- One function activation, suspended at each resolved self call. `ρ` is the
    recursive result type. `β` can also describe an internal evaluation region. -/
inductive Step (α ρ β : Type) where
  | ok (value : β)
  | failed (reason : Failure)
  | call (offset : Nat) (args : α) (resume : ρ → Step α ρ β)

def Step.bind (step : Step α ρ β) (next : β → Step α ρ γ) : Step α ρ γ :=
  match step with
  | .ok value => next value
  | .failed reason => .failed reason
  | .call offset args resume => .call offset args fun value => (resume value).bind next

def Step.fromOutcome (out : Outcome β) (next : β → Step α ρ γ) : Step α ρ γ :=
  match out with
  | .ok value => next value
  | .failed reason => .failed reason

/-- Finite evaluation of an activation. A failed callee never resumes its caller. -/
inductive Evaluates (body : α → Step α ρ ρ) : Step α ρ ρ → Outcome ρ → Prop where
  | ok : Evaluates body (.ok value) (.ok value)
  | failed : Evaluates body (.failed reason) (.failed reason)
  | callOk : Evaluates body (body args) (.ok value) → Evaluates body (resume value) out →
      Evaluates body (.call offset args resume) out
  | callFailed : Evaluates body (body args) (.failed reason) →
      Evaluates body (.call offset args resume) (.failed reason)

theorem Evaluates.deterministic (left : Evaluates body step out)
    (right : Evaluates body step other) : out = other := by
  induction left generalizing other with
  | ok | failed => cases right; rfl
  | callOk _ _ ihCall ihResume =>
    cases right with
    | callOk called resumed =>
      cases Outcome.ok.inj (ihCall called)
      exact ihResume resumed
    | callFailed called => cases ihCall called
  | callFailed _ ihCall =>
    cases right with
    | callOk called _ => cases ihCall called
    | callFailed called => exact ihCall called

/-- Every reached self call preserves the domain and decreases the measure
    relative to the activation's entry arguments. A continuation is checked
    only for successful results of the actual callee. -/
inductive Decreases (body : α → Step α ρ ρ) (requires : α → Prop)
    (measure : α → Nat) (current : α) : Step α ρ ρ → Prop where
  | ok : Decreases body requires measure current (.ok value)
  | failed : Decreases body requires measure current (.failed reason)
  | call : requires next → measure next < measure current →
      (∀ value, Evaluates body (body next) (.ok value) →
        Decreases body requires measure current (resume value)) →
      Decreases body requires measure current (.call offset next resume)

def Valid (body : α → Step α ρ ρ) (requires : α → Prop) (measure : α → Nat) : Prop :=
  ∀ args, requires args → Decreases body requires measure args (body args)

def Satisfies (mode : LawMode) (body : α → Step α ρ ρ) (requires : α → Prop)
    (ensures : α → ρ → Prop) : Prop :=
  match mode with
  | .conditional => ∀ args result, requires args → Evaluates body (body args) (.ok result) →
      ensures args result
  | .total => ∀ args, requires args → ∃ result, Evaluates body (body args) (.ok result) ∧
      ensures args result

theorem Valid.terminates {body : α → Step α ρ ρ} {requires : α → Prop} {measure : α → Nat}
    (valid : Valid body requires measure) (allowed : requires args) :
    ∃ out, Evaluates body (body args) out := by
  induction args using WellFounded.induction (InvImage.wf measure Nat.lt_wfRel.wf) with
  | h args smaller =>
    have visit (step) (checked : Decreases body requires measure args step) :
        ∃ out, Evaluates body step out := by
      induction checked with
      | ok => exact ⟨_, .ok⟩
      | failed => exact ⟨_, .failed⟩
      | call nextAllowed decrease _ resume =>
        obtain ⟨out, called⟩ := smaller _ decrease nextAllowed
        cases out with
        | failed => exact ⟨_, .callFailed called⟩
        | ok value =>
          obtain ⟨out, resumed⟩ := resume value called
          exact ⟨out, .callOk called resumed⟩
    exact visit _ (valid args allowed)

end Zeo.Recursion

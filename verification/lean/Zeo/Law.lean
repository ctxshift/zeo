import Zeo.Outcome

namespace Zeo

inductive LawMode where
  | conditional
  | total

namespace Law

/-- Package ordered arguments in a product, or use Unit for a nullary function. -/
def Satisfies (mode : LawMode) (run : α → Outcome β) (requires : α → Prop)
    (ensures : α → β → Prop) : Prop :=
  match mode with
  | .conditional => ∀ args result, requires args → run args = .ok result → ensures args result
  | .total => ∀ args, requires args → ∃ result, run args = .ok result ∧ ensures args result

/-- A separate obligation for each law. -/
def HasInput (requires : α → Prop) : Prop :=
  ∃ args, requires args

theorem total_implies_conditional {run : α → Outcome β} {requires : α → Prop}
    {ensures : α → β → Prop} (total : Satisfies .total run requires ensures) :
    Satisfies .conditional run requires ensures := by
  intro args result allowed returns
  obtain ⟨value, computed, postcondition⟩ := total args allowed
  cases computed.symm.trans returns
  exact postcondition

theorem failure_refutes_total {run : α → Outcome β} {requires : α → Prop}
    {ensures : α → β → Prop} {args : α} {reason : Failure}
    (allowed : requires args) (fails : run args = .failed reason) :
    ¬Satisfies .total run requires ensures := by
  intro total
  obtain ⟨_, computed, _⟩ := total args allowed
  rw [fails] at computed
  contradiction

@[simp] theorem hasInput_unit (requires : Unit → Prop) :
    HasInput requires ↔ requires () := by
  constructor
  · rintro ⟨⟨⟩, allowed⟩
    exact allowed
  · intro allowed
    exact ⟨(), allowed⟩

end Law
end Zeo

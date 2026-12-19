import Zeo.Law

namespace Zeo.Loop

inductive Control (σ τ ρ : Type) where
  | again (header : σ)
  | exit (afterGuard : τ)
  | returned (value : ρ)

/-- The preheader, checked test and body, and continuation of one source loop. -/
structure Plan (α σ τ ρ : Type) where
  start : α → Outcome (Sum ρ σ)
  step : σ → Outcome (Control σ τ ρ)
  finish : τ → Outcome ρ

def Plan.advance (plan : Plan α σ τ ρ) (state : σ) : Sum σ (Outcome ρ) :=
  match plan.step state with
  | .ok (.again next) => .inl next
  | .ok (.exit store) => .inr (plan.finish store)
  | .ok (.returned value) => .inr (.ok value)
  | .failed reason => .inr (.failed reason)

/-- Finite evaluation. The absence of a derivation supplies no outcome. -/
inductive Evaluates (advance : σ → Sum σ (Outcome ρ)) : σ → Outcome ρ → Prop where
  | done : advance state = .inr out → Evaluates advance state out
  | again : advance state = .inl next → Evaluates advance next out →
      Evaluates advance state out

theorem Evaluates.deterministic {advance : σ → Sum σ (Outcome ρ)}
    (left : Evaluates advance state out) (right : Evaluates advance state other) : out = other := by
  induction left with
  | done h =>
    cases right with
    | done h' => exact Sum.inr.inj (h.symm.trans h')
    | again h' _ => rw [h] at h'; contradiction
  | again h _ ih =>
    cases right with
    | done h' => rw [h] at h'; contradiction
    | again h' rest =>
      cases Sum.inl.inj (h.symm.trans h')
      exact ih rest

def Plan.runs (plan : Plan α σ τ ρ) (args : α) (out : Outcome ρ) : Prop :=
  match plan.start args with
  | .ok (.inr state) => Evaluates plan.advance state out
  | .ok (.inl value) => out = .ok value
  | .failed reason => out = .failed reason

theorem Plan.deterministic (plan : Plan α σ τ ρ)
    (left : plan.runs args out) (right : plan.runs args other) : out = other := by
  unfold runs at left right
  split at left <;> rename_i h <;> rw [h] at right
  · exact left.deterministic right
  · exact left.trans right.symm
  · exact left.trans right.symm

/-- Every admitted arrival initializes the invariant. Each actual backward
    transition preserves it and strictly decreases a measure in Nat. -/
structure Valid (plan : Plan α σ τ ρ) (requires : α → Prop)
    (invariant : α → σ → Prop) (measure : α → σ → Nat) : Prop where
  entry : ∀ args state, requires args → plan.start args = .ok (.inr state) →
    invariant args state
  backEdge : ∀ args state next, requires args → invariant args state →
    plan.advance state = .inl next →
    invariant args next ∧ measure args next < measure args state

def Satisfies (mode : LawMode) (plan : Plan α σ τ ρ) (requires : α → Prop)
    (ensures : α → ρ → Prop) : Prop :=
  match mode with
  | .conditional => ∀ args result, requires args → plan.runs args (.ok result) → ensures args result
  | .total => ∀ args, requires args → ∃ result, plan.runs args (.ok result) ∧ ensures args result

/-- Prove an outcome specification by handling the finite terminal edges.
    The back-edge certificate supplies the well-founded induction. -/
theorem Valid.converges {plan : Plan α σ τ ρ} {requires : α → Prop}
    {invariant : α → σ → Prop} {measure : α → σ → Nat}
    (valid : Valid plan requires invariant measure) (allowed : requires args)
    (accepts : Outcome ρ → Prop)
    (early : ∀ result, plan.start args = .ok (.inl result) → accepts (.ok result))
    (failed : ∀ reason, plan.start args = .failed reason → accepts (.failed reason))
    (terminal : ∀ state out, invariant args state → plan.advance state = .inr out → accepts out) :
    ∃ out, plan.runs args out ∧ accepts out := by
  have visit : ∀ state, invariant args state → ∃ out, Evaluates plan.advance state out ∧ accepts out := by
    intro state
    induction state using WellFounded.induction (InvImage.wf (measure args) Nat.lt_wfRel.wf) with
    | h state ih =>
      intro inv
      cases edge : plan.advance state with
      | inl next =>
        obtain ⟨preserved, smaller⟩ := valid.backEdge args state next allowed inv edge
        obtain ⟨out, run, accepted⟩ := ih next smaller preserved
        exact ⟨out, .again edge run, accepted⟩
      | inr out => exact ⟨out, .done edge, terminal state out inv edge⟩
  unfold Plan.runs
  split <;> rename_i h
  · exact visit _ (valid.entry args _ allowed h)
  · exact ⟨_, rfl, early _ h⟩
  · exact ⟨_, rfl, failed _ h⟩

theorem Valid.terminates {plan : Plan α σ τ ρ} {requires : α → Prop}
    {invariant : α → σ → Prop} {measure : α → σ → Nat}
    (valid : Valid plan requires invariant measure) (allowed : requires args) :
    ∃ out, plan.runs args out :=
  let ⟨out, runs, _⟩ := valid.converges allowed (fun _ => True)
    (fun _ _ => trivial) (fun _ _ => trivial) (fun _ _ _ _ => trivial)
  ⟨out, runs⟩

end Zeo.Loop

by
  let plan := ZeoLaws.law_search.plan
  constructor
  · rintro ⟨view, needle⟩ state _ entered
    have started : plan.start (view, needle) =
        .ok (.inr ⟨view, needle, view.lengthWord (by decide), Word.ofInt _ 0⟩) := rfl
    change plan.start (view, needle) = _ at entered
    rw [started] at entered
    cases entered
    simp [ZeoLaws.law_search.invariant, toInt, Word.ofInt]
  · rintro ⟨view, needle⟩ ⟨data, key, length, index⟩ next _ inv edge
    change data = view ∧ key = needle ∧ length = view.lengthWord (by decide) ∧
      (toInt index).toNat ≤ view.length ∧
      (∀ j < (toInt index).toNat, view.items[j]? ≠ some needle) at inv
    obtain ⟨sameData, sameKey, sameLength, _, skipped⟩ := inv
    subst data key length
    have nonneg : 0 ≤ toInt index := (Word.toInt_fits index).1
    have step : plan.step ⟨view, needle, view.lengthWord (by decide), index⟩ =
        (if Word.lt index (view.lengthWord (by decide)) then
          Outcome.bind (view.get (toInt index)) fun value =>
            if Word.eq value needle then .ok (.returned (some index))
            else Outcome.bind (Word.binary .trap .add index (Word.ofInt _ 1))
              (fun updated => .ok (.again ⟨view, needle, view.lengthWord (by decide), updated⟩))
        else .ok (.exit ⟨view, needle, view.lengthWord (by decide), index⟩)) := rfl
    change plan.advance _ = .inl next at edge
    simp only [Loop.Plan.advance, step, Word.lt, decide_eq_true_eq,
      ReadOnlySlice.toInt_lengthWord] at edge
    by_cases guard : toInt index < (view.length : Int)
    · have inside : (toInt index).toNat < view.length := by omega
      have read := view.get_of_lt _ inside
      rw [Int.toNat_of_nonneg nonneg] at read
      simp only [if_pos guard, read, Outcome.bind_ok, Word.eq, decide_eq_true_eq] at edge
      by_cases hit : getElem view.items (toInt index).toNat inside = needle
      · simp [hit] at edge
      · obtain ⟨updated, inc, increased⟩ := view.incrementIndex (by decide) index guard
        simp [hit, inc] at edge
        subst next
        change (view = view ∧ needle = needle ∧ _ ∧ (toInt updated).toNat ≤ view.length ∧
          (∀ j < (toInt updated).toNat, view.items[j]? ≠ some needle)) ∧ _
        refine ⟨⟨rfl, rfl, rfl, by rw [increased]; omega, ?_⟩, ?_⟩
        · rw [increased]
          intro j before
          by_cases earlier : j < (toInt index).toNat
          · exact skipped j earlier
          · have equal : j = (toInt index).toNat := by omega
            subst j
            simpa [List.getElem?_eq_getElem inside] using hit
        · change view.length - (toInt updated).toNat <
            view.length - (toInt index).toNat
          rw [increased]
          omega
    · simp [guard] at edge

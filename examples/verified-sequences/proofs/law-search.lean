by
  let plan := ZeoLaws.law_search.plan
  rintro ⟨view, needle⟩ allowed
  have started : plan.start (view, needle) =
      .ok (.inr ⟨view, needle, view.lengthWord (by decide), Word.ofInt _ 0⟩) := rfl
  obtain ⟨out, ran, accepted⟩ := ZeoProofs.law_search.loopValid.converges allowed
    (fun out => ∃ result, out = .ok result ∧ ZeoLaws.law_search.post view needle result)
    (by intro result h; change plan.start _ = _ at h; rw [started] at h; cases h)
    (by intro reason h; change plan.start _ = _ at h; rw [started] at h; cases h)
    (by
      rintro ⟨data, key, length, index⟩ out inv terminal
      change data = view ∧ key = needle ∧ length = view.lengthWord (by decide) ∧
        (toInt index).toNat ≤ view.length ∧
        (∀ j < (toInt index).toNat, view.items[j]? ≠ some needle) at inv
      obtain ⟨sameData, sameKey, sameLength, within, skipped⟩ := inv
      subst data key length
      have nonneg : 0 ≤ toInt index := (Word.toInt_fits index).1
      have step : plan.step ⟨view, needle, view.lengthWord (by decide), index⟩ =
          (if Word.lt index (view.lengthWord (by decide)) then
            Outcome.bind (view.get (toInt index)) fun value =>
              if Word.eq value needle then .ok (.returned (some index))
              else Outcome.bind (Word.binary .trap .add index (Word.ofInt _ 1))
                (fun updated => .ok (.again ⟨view, needle, view.lengthWord (by decide), updated⟩))
          else .ok (.exit ⟨view, needle, view.lengthWord (by decide), index⟩)) := rfl
      change plan.advance _ = .inr out at terminal
      simp only [Loop.Plan.advance, step, Word.lt, decide_eq_true_eq,
        ReadOnlySlice.toInt_lengthWord] at terminal
      by_cases guard : toInt index < (view.length : Int)
      · have inside : (toInt index).toNat < view.length := by omega
        have read := view.get_of_lt _ inside
        rw [Int.toNat_of_nonneg nonneg] at read
        simp only [if_pos guard, read, Outcome.bind_ok, Word.eq, decide_eq_true_eq] at terminal
        by_cases hit : getElem view.items (toInt index).toNat inside = needle
        · simp [hit] at terminal
          exact ⟨some index, terminal.symm,
            ⟨inside, by simpa [List.getElem?_eq_getElem inside] using hit, skipped⟩⟩
        · obtain ⟨updated, inc, _⟩ := view.incrementIndex (by decide) index guard
          simp [hit, inc] at terminal
      · simp [guard] at terminal
        change Outcome.ok none = out at terminal
        exact ⟨none, terminal.symm, fun j before => skipped j (by omega)⟩)
  obtain ⟨result, rfl, post⟩ := accepted
  exact ⟨result, ran, post⟩

by
  let plan := ZeoLaws.law_count.plan
  let zero := Word.ofInt (IntType.u 8) 0
  let one := Word.ofInt (IntType.u 8) 1
  rintro ⟨limit, stop⟩ allowed
  have started : plan.start (limit, stop) = .ok (.inr ⟨limit, stop, zero⟩) := rfl
  obtain ⟨out, ran, accepted⟩ := ZeoProofs.law_count.loopValid.converges allowed
    (fun out => ∃ result, out = .ok result ∧ ZeoLaws.law_count.post limit stop result)
    (by intro result h; change plan.start (limit, stop) = _ at h; rw [started] at h; cases h)
    (by intro reason h; change plan.start (limit, stop) = _ at h; rw [started] at h; cases h)
    (by
      rintro ⟨bound, cutoff, index⟩ out inv terminal
      change bound = limit ∧ cutoff = stop ∧ toInt index ≤ toInt limit ∧ toInt index ≤ toInt stop at inv
      obtain ⟨rfl, rfl, withinLimit, withinStop⟩ := inv
      have step : plan.step ⟨bound, cutoff, index⟩ =
          (if Word.lt index bound then
            if Word.ge index cutoff then .ok (.returned index)
            else Outcome.bind (Word.binary .trap .add index one)
              (fun updated => .ok (.again ⟨bound, cutoff, updated⟩))
          else .ok (.exit ⟨bound, cutoff, index⟩)) := rfl
      change plan.advance ⟨bound, cutoff, index⟩ = .inr out at terminal
      simp only [Loop.Plan.advance, step, Word.lt, Word.ge, Word.le, decide_eq_true_eq] at terminal
      by_cases limitTest : toInt index < toInt bound
      · by_cases stopTest : toInt cutoff ≤ toInt index
        · simp [limitTest, stopTest] at terminal
          exact ⟨index, terminal.symm, show toInt index = min (toInt bound) (toInt cutoff) by omega⟩
        · have maxBound : toInt bound ≤ 255 := (Word.toInt_fits bound).2
          have nonnegative : 0 ≤ toInt index := (Word.toInt_fits index).1
          have fits : (IntType.u 8).Fits (toInt index + 1) := by
            change 0 ≤ toInt index + 1 ∧ toInt index + 1 ≤ 255
            omega
          have inc : Word.binary .trap .add index one = .ok (Word.ofInt (IntType.u 8) (toInt index + 1)) := by
            unfold Word.binary
            rw [show toInt one = 1 from by decide]
            exact Word.finish_of_fits .trap fits
          simp [limitTest, stopTest, inc] at terminal
      · simp [limitTest] at terminal
        change Outcome.ok index = out at terminal
        exact ⟨index, terminal.symm, show toInt index = min (toInt bound) (toInt cutoff) by omega⟩)
  obtain ⟨result, rfl, post⟩ := accepted
  exact ⟨result, ran, post⟩

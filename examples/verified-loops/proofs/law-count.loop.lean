by
  let plan := ZeoLaws.law_count.plan
  let zero := Word.ofInt (IntType.u 8) 0
  let one := Word.ofInt (IntType.u 8) 1
  constructor
  · rintro ⟨limit, stop⟩ state _ entered
    change Outcome.ok (Sum.inr ⟨limit, stop, zero⟩) = .ok (.inr state) at entered
    cases entered
    have lower (x : Word (IntType.u 8)) : 0 ≤ toInt x := (Word.toInt_fits x).1
    change limit = limit ∧ stop = stop ∧ 0 ≤ toInt limit ∧ 0 ≤ toInt stop
    exact ⟨rfl, rfl, lower limit, lower stop⟩
  · rintro ⟨limit, stop⟩ ⟨bound, cutoff, index⟩ next _ inv edge
    change bound = limit ∧ cutoff = stop ∧ toInt index ≤ toInt limit ∧ toInt index ≤ toInt stop at inv
    obtain ⟨rfl, rfl, withinLimit, withinStop⟩ := inv
    have step : plan.step ⟨bound, cutoff, index⟩ =
        (if Word.lt index bound then
          if Word.ge index cutoff then .ok (.returned index)
          else Outcome.bind (Word.binary .trap .add index one)
            (fun updated => .ok (.again ⟨bound, cutoff, updated⟩))
        else .ok (.exit ⟨bound, cutoff, index⟩)) := rfl
    change plan.advance ⟨bound, cutoff, index⟩ = .inl next at edge
    simp only [Loop.Plan.advance, step, Word.lt, Word.ge, Word.le, decide_eq_true_eq] at edge
    by_cases limitTest : toInt index < toInt bound
    · by_cases stopTest : toInt cutoff ≤ toInt index
      · simp [limitTest, stopTest] at edge
      · have maxBound : toInt bound ≤ 255 := (Word.toInt_fits bound).2
        have nonnegative : 0 ≤ toInt index := (Word.toInt_fits index).1
        have fits : (IntType.u 8).Fits (toInt index + 1) := by
          change 0 ≤ toInt index + 1 ∧ toInt index + 1 ≤ 255
          omega
        let updated := Word.ofInt (IntType.u 8) (toInt index + 1)
        have inc : Word.binary .trap .add index one = .ok updated := by
          unfold Word.binary
          rw [show toInt one = 1 from by decide]
          exact Word.finish_of_fits .trap fits
        simp [limitTest, stopTest, inc] at edge
        subst next
        have increased : toInt updated = toInt index + 1 := Word.toInt_ofInt fits
        change (bound = bound ∧ cutoff = cutoff ∧ toInt updated ≤ toInt bound ∧
          toInt updated ≤ toInt cutoff) ∧
          (toInt bound - toInt updated).toNat < (toInt bound - toInt index).toNat
        exact ⟨⟨rfl, rfl, by omega, by omega⟩, by omega⟩
    · simp [limitTest] at edge

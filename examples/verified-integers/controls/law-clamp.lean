by
  let lower := Word.ofInt (IntType.i 32) (-10)
  let value := Word.ofInt (IntType.i 32) 0
  let upper := Word.ofInt (IntType.i 32) 5
  have admitted : ZeoLaws.law_clamp.pre value lower upper := by
    change toInt lower ≤ toInt upper
    decide
  have computedWrong : ZeoLaws.law_clamp.run (value, lower, upper) = .ok upper := rfl
  have badPost : ¬ ZeoLaws.law_clamp.post value lower upper upper := by
    intro ⟨exactValue, _⟩
    have unequal : toInt upper ≠ min (toInt upper) (max (toInt lower) (toInt value)) := by
      decide
    exact unequal exactValue
  have refutation : ¬ ZeoLaws.law_clamp.property := by
    intro total
    obtain ⟨result, computed, post⟩ := total (value, lower, upper) admitted
    rw [computedWrong] at computed
    cases computed
    exact badPost post
  -- The checker asks for the original property on the changed implementation.
  exact refutation

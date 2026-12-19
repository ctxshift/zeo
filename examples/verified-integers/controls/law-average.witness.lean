by
  have refutation : ¬ ZeoLaws.law_average.hasInput := by
    rintro ⟨_, impossible⟩
    exact impossible
  -- The total property still holds, but there is no admitted input.
  exact refutation

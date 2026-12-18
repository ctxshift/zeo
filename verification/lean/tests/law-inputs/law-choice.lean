by
  intro args _
  rcases args with ⟨flag, left, right⟩
  cases flag <;> exact ⟨_, rfl, rfl⟩

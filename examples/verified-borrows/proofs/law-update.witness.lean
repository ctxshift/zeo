by
  let zero := Word.ofInt (IntType.u 8) 0
  let one := Word.ofInt (IntType.u 8) 1
  refine ⟨⟨⟨[zero, one], rfl⟩, Word.ofInt _ 0, one, zero⟩, ?_⟩
  exact ⟨rfl, zero, one, rfl, by decide⟩

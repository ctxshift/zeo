by
  let zero := Word.ofInt (IntType.i 32) 0
  refine ⟨zero, zero, zero, Int.le_refl _, zero, ?_⟩
  simp [zeo_model, Word.lt, Word.gt, zero]

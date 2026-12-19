by
  let zero := Word.ofInt (IntType.i 32) 0
  let one := Word.ofInt (IntType.i 32) 1
  refine ⟨zero, trivial, one, ?_⟩
  have zeroValue : toInt zero = 0 := by decide
  have oneValue : toInt one = 1 := by decide
  have fits : (IntType.i 32).Fits (0 + 1) := by decide
  simp only [zeo_model, Word.binary, zeroValue,
    show toInt (Word.ofInt (IntType.i 32) 1) = 1 from oneValue,
    Word.finish_of_fits .trap fits, Outcome.bind_ok]
  rfl

by
  intro value admitted
  change toInt value ≤ 1 at admitted
  have one : toInt (Word.ofInt (IntType.u 2) 1) = 1 := by decide
  have fits : (IntType.u 2).Fits (toInt value + 1) := by
    change 0 ≤ toInt value + 1 ∧ toInt value + 1 ≤ 3
    have lower : 0 ≤ toInt value := (Word.toInt_fits value).1
    omega
  simp only [zeo_model, Word.binary, one, Word.finish_of_fits .trap fits, Outcome.bind_ok]
  exact Word.toInt_ofInt fits

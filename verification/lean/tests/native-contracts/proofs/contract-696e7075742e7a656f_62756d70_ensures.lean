by
  intro value _
  have one : toInt (Word.ofInt (IntType.i 32) 1) = 1 := by decide
  by_cases fits : (IntType.i 32).Fits (toInt value + 1)
  · simp only [zeo_model, Word.binary, one, Word.finish_of_fits .trap fits, Outcome.bind_ok]
    exact Word.toInt_ofInt fits
  · simpa only [zeo_model, Word.binary, one, Word.finish, if_neg fits, Outcome.bind_failed]

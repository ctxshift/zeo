by
  intro occupied room
  have one : toInt (Word.ofInt (IntType.u 8) 1) = 1 := by decide
  have fits : (IntType.u 8).Fits (toInt occupied + 1) := by
    change 0 ≤ toInt occupied + 1 ∧ toInt occupied + 1 ≤ 255
    have lower : 0 ≤ toInt occupied := (Word.toInt_fits occupied).1
    change toInt occupied < 255 at room
    omega
  refine ⟨Word.ofInt (IntType.u 8) (toInt occupied + 1), ?_, Word.toInt_ofInt fits⟩
  simp only [ZeoLaws.law_arrival.run,
    ZeoGenerated.fn_6f63637570616e63792e7a656f_7265636f72645f6172726976616c_,
    Word.binary, one, Word.finish_of_fits .trap fits, Outcome.bind_ok]

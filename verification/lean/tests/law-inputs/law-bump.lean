by
  intro x allowed
  have one : toInt (Word.ofInt (IntType.i 8) 1) = 1 := by decide
  have fits : (IntType.i 8).Fits (toInt x + 1) := by
    change -128 ≤ toInt x + 1 ∧ toInt x + 1 ≤ 127
    have lower : -128 ≤ toInt x := (Word.toInt_fits x).1
    have upper : toInt x < 127 := allowed
    omega
  refine ⟨Word.ofInt (IntType.i 8) (toInt x + 1), ?_, Word.toInt_ofInt fits⟩
  simp only [ZeoLaws.law_bump.run, ZeoGenerated.fn_696e7075742e7a656f_62756d70_,
    Word.binary, one, Word.finish_of_fits .trap fits, Outcome.bind_ok]

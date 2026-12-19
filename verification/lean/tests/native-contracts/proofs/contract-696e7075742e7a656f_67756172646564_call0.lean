by
  intro value _
  have zero : toInt (Word.ofInt (IntType.i 32) 0) = 0 := by decide
  simp only [zeo_model, ZeoGenerated.fn_696e7075742e7a656f_706f736974697665_.pre,
    Word.gt, Word.lt, zero, decide_eq_true_eq]
  split <;> simp_all

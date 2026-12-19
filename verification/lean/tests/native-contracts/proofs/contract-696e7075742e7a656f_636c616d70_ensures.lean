by
  intro value lower upper ordered
  change toInt lower ≤ toInt upper at ordered
  by_cases below : toInt value < toInt lower
  · simp [zeo_model, Word.lt, below, ZeoGenerated.fn_696e7075742e7a656f_636c616d70_.post, ordered]
  · by_cases above : toInt upper < toInt value
    · simp [zeo_model, Word.lt, Word.gt, below, above,
        ZeoGenerated.fn_696e7075742e7a656f_636c616d70_.post, ordered]
    · simp [zeo_model, Word.lt, Word.gt, below, above,
        ZeoGenerated.fn_696e7075742e7a656f_636c616d70_.post]
      omega

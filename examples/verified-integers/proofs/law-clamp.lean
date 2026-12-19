by
  let clamp := ZeoGenerated.fn_616c676f726974686d732e7a656f_636c616d70_
  have branch (value lower upper : Word (IntType.i 32)) :
      clamp value lower upper =
        (if Word.lt value lower then .ok lower
         else if Word.gt value upper then .ok upper
         else .ok value) := rfl
  have unchanged (value lower upper : Word (IntType.i 32))
      (above : toInt lower ≤ toInt value) (below : toInt value ≤ toInt upper) :
      clamp value lower upper = .ok value := by
    rw [branch]
    simp [Word.lt, Word.gt, Int.not_lt.mpr above, Int.not_lt.mpr below]

  intro ⟨value, lower, upper⟩ ordered
  change toInt lower ≤ toInt upper at ordered
  by_cases below : toInt value < toInt lower
  · refine ⟨lower, ?_, ?_⟩
    · change clamp value lower upper = .ok lower
      simp [branch, Word.lt, below]
    · change ZeoLaws.law_clamp.post value lower upper lower
      refine ⟨?_, Int.le_refl _, ordered, unchanged lower lower upper (Int.le_refl _) ordered⟩
      simp [Int.max_eq_left (Int.le_of_lt below), Int.min_eq_right ordered]
  · by_cases above : toInt upper < toInt value
    · refine ⟨upper, ?_, ?_⟩
      · change clamp value lower upper = .ok upper
        simp [branch, Word.lt, Word.gt, below, above]
      · change ZeoLaws.law_clamp.post value lower upper upper
        refine ⟨?_, ordered, Int.le_refl _, unchanged upper lower upper ordered (Int.le_refl _)⟩
        simp [Int.max_eq_right (show toInt lower ≤ toInt value by omega),
          Int.min_eq_left (Int.le_of_lt above)]
    · have within_lower : toInt lower ≤ toInt value := by omega
      have within_upper : toInt value ≤ toInt upper := by omega
      refine ⟨value, unchanged value lower upper within_lower within_upper, ?_⟩
      change ZeoLaws.law_clamp.post value lower upper value
      refine ⟨?_, within_lower, within_upper, unchanged value lower upper within_lower within_upper⟩
      simp [Int.max_eq_right within_lower, Int.min_eq_right within_upper]

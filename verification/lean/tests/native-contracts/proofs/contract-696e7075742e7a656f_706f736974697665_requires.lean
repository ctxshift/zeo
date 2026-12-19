by
  refine ⟨Word.ofInt (IntType.i 32) 1, ?_⟩
  change toInt (Word.ofInt (IntType.i 32) 1) > 0
  decide

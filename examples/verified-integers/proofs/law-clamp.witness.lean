⟨(Word.ofInt (IntType.i 32) 0, Word.ofInt (IntType.i 32) (-1), Word.ofInt (IntType.i 32) 1), by
  change toInt (Word.ofInt (IntType.i 32) (-1)) ≤ toInt (Word.ofInt (IntType.i 32) 1)
  decide⟩

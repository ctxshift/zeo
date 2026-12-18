by
  intro x result allowed computed
  change x = Word.ofInt (IntType.i 8) 0 at allowed
  subst x
  cases computed

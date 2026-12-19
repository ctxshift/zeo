by
  -- This input is admitted by the same precondition in both modes.
  let u32 := IntType.u 32
  let largest := Word.ofInt u32 4294967295
  have fits : u32.Fits 4294967295 := by decide
  have decode : toInt largest = 4294967295 := Word.toInt_ofInt fits
  have tooLarge : ¬ u32.Fits (4294967295 + 4294967295) := by decide
  have model (left right : Word u32) : ZeoLaws.law_naive.run (left, right) =
      (Word.binary .trap .add left right).bind (fun sum =>
        (Word.binary .trap .div sum (Word.ofInt u32 2)).bind Outcome.ok) := rfl
  have overflow : ZeoLaws.law_naive.run (largest, largest) = .failed .integerOverflow := by
    rw [model]
    have addition : Word.binary .trap .add largest largest = .failed .integerOverflow := by
      simp only [Word.binary, decode, Word.finish, if_neg tooLarge]
    rw [addition, Outcome.bind_failed]
  have refutation : ¬ ZeoLaws.law_naive.property :=
    Law.failure_refutes_total (args := (largest, largest)) trivial overflow
  -- The checker asks for the total property. The counterexample proves its negation.
  exact refutation

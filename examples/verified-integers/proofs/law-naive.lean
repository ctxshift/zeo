by
  intro ⟨left, right⟩ result _ computed
  let u32 := IntType.u 32
  let sum := toInt left + toInt right
  let two := Word.ofInt u32 2
  have model : ZeoLaws.law_naive.run (left, right) =
      Outcome.bind (Word.finish u32 .trap sum)
        (fun added => Outcome.bind (Word.binary .trap .div added two) Outcome.ok) := rfl
  rw [model] at computed
  by_cases sumFits : u32.Fits sum
  · have nonnegative : 0 ≤ sum := sumFits.1
    have quotientFits : u32.Fits (sum / 2) := by
      change 0 ≤ sum ∧ sum ≤ 4294967295 at sumFits
      change 0 ≤ sum / 2 ∧ sum / 2 ≤ 4294967295
      omega
    have decodeTwo : toInt two = 2 := by decide
    have div : Word.binary .trap .div (Word.ofInt u32 sum) two =
        .ok (Word.ofInt u32 (sum / 2)) := by
      simp [Word.binary, Word.toInt_ofInt sumFits, decodeTwo,
        Int.tdiv_eq_ediv_of_nonneg nonnegative, Word.finish_of_fits .trap quotientFits]
    simp only [Word.finish_of_fits .trap sumFits, Outcome.bind_ok, div] at computed
    cases computed
    exact Word.toInt_ofInt quotientFits
  · simp [Word.finish, sumFits, Outcome.bind] at computed
